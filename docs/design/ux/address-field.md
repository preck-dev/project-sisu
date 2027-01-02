<!-- Copyright (c) Preck.Dev

     This Source Code Form is subject to the terms of the Mozilla Public
     License, v. 2.0. If a copy of the MPL was not distributed with this
     file, You can obtain one at https://mozilla.org/MPL/2.0/. -->

# Specification: the address field

- **Status:** proposed; it becomes the specification when its pull request is merged. The default search engine is Brave Search (changed on 1 January 2027, issue #2711); from 10 December 2026 until then it was Qwant. This document first left the default open until the owner answered [decision 2 of the UX direction](../ux-direction.md#7-decisions-for-the-owner); that earlier statement is withdrawn
- **Date:** 10 December 2026
- **Revised:** 10 December 2026, by issue [#132](https://github.com/Preckster/project-sisu/issues/132), to the owner's decision 2 of the UX direction. Each changed statement carries the mark "(changed by decision 2 of the UX direction)"; what was taken out is listed in [section 11](#11-for-the-owner)
- **Issue:** [#74](https://github.com/Preckster/project-sisu/issues/74)
- **Builds on:** [the UX direction](../ux-direction.md), sections 3.3, 5.4 and 8
- **Touches:** #73 (commands and keys), #75 (the site button), #77 (messages for what the browser cannot do), #78 (the welcome page, which has no choice of engine and takes nothing from this document) (changed by decision 2 of the UX direction), #79 (settings), #72 (the screen-reader trial) and #55 (the minimal window)

The address field is where a person says where to go, and where the browser says where the person is. This document settles what the field shows, what it suggests, what it does when Enter is pressed, and what it sends over the network, as rules that a developer can build and a reviewer can test. Each rule has a short name (D1, G3, S8, W4 and so on) so that code, tests and review comments can point at it.

It is a specification for a browser that does not have this field yet. Nothing in it has been tried with people. Where a number or an order is a judgement and not a finding, the text says so, and [section 13](#13-assumptions-and-limits) collects those places.

## In brief

| Question | Answer |
| --- | --- |
| What does the field show? | The address of the page on screen, without `https://`, on one line. The name of the site (for `news.example.co.uk`, that is `example.co.uk`) is in the strongest colour and is never cut off; everything else is dimmer. A page without encryption has the words "Not secure" in front of it. Clicking in the field shows the whole address. |
| How are misleading addresses handled? | By four rules that do most of the work: only the site's name is strong (D7); a user name in front of an `@` is never shown and never sent (D3, S4); a long address is cut at its end and a long host from its front, never the other way round (D12); and letters that look like other letters are shown in their coded `xn--` form (D6). [Section 3.4](#34-worked-examples) works 41 examples through the rules. |
| What does it suggest? | By default only what is already on the computer: open tabs, bookmarks and history, in that order, seven rows at most, each labelled in words. Above them, one line always says what Enter will do. |
| What does Enter do? | It goes to the text if the text is an address, and searches for it otherwise. Nine rules decide which, with no network lookup ([section 5](#5-what-enter-does-an-address-or-a-search)). A leading `?` always searches. |
| Which search engine? | Brave Search, by default (changed on 1 January 2027, issue #2711). The engine is a setting (`search.engine`) that the person can change in Settings, under Search. There is always one: no screen asks the person to choose an engine first, and the state "none chosen yet" no longer exists (changed by decision 2 of the UX direction). |
| What is sent while typing? | With default settings, nothing: no request, no name lookup, no connection opened in advance. A switch, off by default, lets the search engine suggest as the person types. Brave Search, the default engine, has no suggestion address on the list: it is looked at when suggestions are built, and they stay off. With Qwant, Qwant's suggestion service would receive the text typed so far, after each short pause, with the computer's IP address and the browser's name and version, and nothing else (changed by decision 2 of the UX direction). [Section 6](#6-the-switch-for-suggestions-from-the-search-engine) gives the wording and the full list of what is sent, and [section 6.4](#64-what-qwants-suggestion-service-receives) what Qwant says about it, with sources. |
| How is "nothing" checked? | By a test that watches the whole program at the level of the operating system while a script types in the field, and fails on any network connection ([section 9.1](#91-t1-typing-with-default-settings-causes-no-network-request)). The method was tried on 10 December 2026 on a few small programs; it has not yet been run on the browser's window, which is not on `dev`. |
| What is new for the owner? | Nothing to decide. Decision 2 is answered (Brave Search; changed on 1 January 2027, issue #2711); [section 11](#11-for-the-owner) says what it changed in this field, and [section 6.4](#64-what-qwants-suggestion-service-receives) says what is not known about Qwant's suggestion service (changed by decision 2 of the UX direction). |

## 1. What issue #74 asks for, and where it is

| Issue #74 and its ticket ask for | Where |
| --- | --- |
| Rules for showing an address | [Section 3.2](#32-the-rules) and [section 3.3](#33-the-look-alike-check-d6) |
| Worked examples: long, internationalised, misleading, `http:`, `file:`, internal pages, data and blob addresses | [Section 3.4](#34-worked-examples) |
| Suggestions from history, bookmarks and open tabs only by default; their order; how many; how each kind is labelled; what happens with no match | [Section 4](#4-what-the-field-suggests) |
| Search when the text is not an address, with the engine as a setting | [Section 5](#5-what-enter-does-an-address-or-a-search) |
| The switch for search suggestions: its wording, and a plain statement of what is sent | [Section 6](#6-the-switch-for-suggestions-from-the-search-engine) |
| Keyboard behaviour, focus, and what a screen reader announces | [Section 7](#7-keyboard-pointer-and-focus) and [section 8](#8-what-a-screen-reader-announces) |
| A test that typing with default settings causes no network request | [Section 9.1](#91-t1-typing-with-default-settings-causes-no-network-request) |

## 2. Words used here

| Word | Meaning |
| --- | --- |
| Address | A URL, as the URL Standard defines it.[1] The engine's URL parser, the `url` crate, is the only thing that reads one. |
| Host | The part of an address that names the machine: `news.example.co.uk`. It is made of labels separated by dots. |
| Public suffix | An ending under which anybody can register a name: `com`, `co.uk`. The Public Suffix List says which endings these are.[6] The engine already carries the list and reads it (`components/shared/net/pub_domains.rs`). |
| Site name | The public suffix and the one label before it: `example.co.uk`. The standards call it the registrable domain.[1] It is the part a person or company registered, and the only part of an address that the owner of another site cannot write freely. |
| Resting form | What the field shows when it does not have focus. |
| Focused form | What the field shows when it has focus and has not been edited. |
| Unsubmitted text | Text the person has typed or changed and not yet sent with Enter. |
| The Enter line | The first line of the panel under the field. It says what pressing Enter will do. |
| Row | One suggestion in the list under the Enter line. |
| The engine | The search engine named by the setting `search.engine`: Brave Search until the person changes it (changed on 1 January 2027, issue #2711). Not the browser's own engine, which this document calls "the browser's engine" where it has to. |
| Example Search | A made-up engine name that drawings and examples use where it does not matter which engine is meant. With default settings the name shown to the person is Brave Search (changed on 1 January 2027, issue #2711). |

Names such as `example.com`, `example.org`, `evil.test` and `tripwire.invalid` are reserved for documents and tests and belong to nobody.[18]

## 3. What the field shows

### 3.1 Two forms

```text
 resting    (S) news.example.co.uk/world/europe/2026/12/a-long-headline-ab…  * |
 focused    (S) https://news.example.co.uk/world/europe/2026/12/a-long-headl * |
 no encryption  (S) Not secure  example.com/login                             * |
 new tab    (S) Search or enter an address_                                  * |
```

`(S)` is the site button of #75 and `*` the bookmark star. **The star is in every line**, also while the field has the keyboard and on a page that cannot be kept (the last line), where it is greyed ([rule BK1 and BK4 of the bookmarks](bookmarks.md)). In the first line `example.co.uk` is in the strongest colour and the rest is dimmer.

- **Resting:** short, and built to answer one question at a glance: whose page is this?
- **Focused:** the whole address, so that it can be read, copied and edited. Focusing the field selects all of it ([section 8, item 9 of the UX direction](../ux-direction.md#8-what-the-minimal-window-of-55-should-already-respect)).

**As built (issue [#545](https://github.com/Preckster/project-sisu/issues/545)).** The resting form is drawn by `preck/shell/src/resting.rs`, with the examples of section 3.4 about misleading addresses among its tests. Where it does less than the rules below, it shows more of the coded form, never less of the site's name: every host is shown in the `xn--` form the parser gives (the look-alike check of D6 is not built), and nothing after the host is decoded (D9), so the case of D10 does not arise. The words "Not secure" of D4 are those of the site button, which now stands inside the field. The line of D13 about an address that is too long is not built.

### 3.2 The rules

**D1. The address comes from the tab, as a parsed address.** The field shows the address of the document that is on screen in the active tab. Every part it shows (scheme, host, port, path) is asked of the parser. No rule below is carried out by cutting up a string.

**D2. The field never names a page that is not on screen, except one the person chose.** When the person starts a load from the field, from a bookmark or from history, the field shows that address at once, and keeps it if the load fails, so that it can be corrected. When a page starts a load (a link, a script, a redirect), the field keeps the address of the page still on screen and changes in the same frame in which the new page replaces it. A browser that updates its address display late can be made to show a trusted address over another site's content.[2]

**D3. A user name and a password are never shown,** in either form, in a row of the list, or in a tooltip. An address may carry them in front of the host (`https://name:secret@example.org/`), and they can be mistaken for the host.[1] They are also not kept: [S4](#51-the-rules) removes them before the address is loaded.

**D4. The scheme is words, or nothing.** In the resting form `https://` is not shown. `http://` is not shown either: the words **Not secure** stand in front of the address, in a label that is not part of the field's text and cannot be selected or edited. The URL Standard allows a scheme to be replaced by "a human-readable string" of this kind.[1] Chrome uses the same two words.[22] Every other scheme is shown as it is ([D11](#32-the-rules)). The label is driven by the state of the connection that the site button of #75 uses, not by the letters of the scheme alone: a page reached by going on past a certificate warning is "Not secure" too. This document fixes the label's words and place; #75 owns the states.

**D5. The host is shown whole, in lower case, as the parser gives it.** No label is hidden: `www.example.org` is shown as `www.example.org`. Chrome often leaves out `www` and `m`;[2] we do not, because then two different addresses look the same, and because what is shown should be what is copied. A numeric host is shown in its ordinary form: the parser turns `http://3232235777/` into `192.168.1.1`, and that is what the field shows.[2]

**D6. A label is shown in its own script only if it passes the look-alike check** of [section 3.3](#33-the-look-alike-check-d6). Otherwise it is shown in the coded form that starts with `xn--`. The decision is made for each label by itself, as Chrome does.[3]

**D7. The site name is in the strongest colour; everything else in the field is in the dimmer one.** The site name is worked out from the Public Suffix List (`reg_suffix` in the engine). Highlighting "the most important part of a domain name" is one of the uses that list names for itself, and it is what Chromium's guidelines recommend.[6][2] If the host is a numeric address, or has no site name (`localhost`, a single word, or a public suffix by itself), the whole host is strong. Both colours meet the contrast for text, 4.5 to 1 against the field.[13] Colour is not the only carrier of this information ([section 8](#8-what-a-screen-reader-announces), A2): the site name is given to assistive tools in words, and it heads the site panel of #75.

**D8. A port is shown only when it is not the usual one for the scheme,** after the host, in the dimmer colour: `example.org:8443`.

**D9. The path, the query and the fragment are dim, and are decoded for reading only where that is safe.** In the resting form, a run of `%XX` codes is replaced by the character it stands for only when all of these hold: the bytes are valid UTF-8 for a character outside ASCII; the character is a letter, a digit or a punctuation mark (Unicode general categories L, N and P), or a combining mark directly after a letter decoded in the same run; the character is not one that text display ignores (`Default_Ignorable_Code_Point`); and its look-alike form ([section 3.3](#33-the-look-alike-check-d6), the skeleton) contains none of `/ . : ? # @ % \` and no space. Everything else stays coded: every coded ASCII character (so `%20`, `%2F` and `%2E` stay as they are), spaces of every kind, direction marks, line breaks, symbols and emoji. The URL Standard asks for decoding "unless that renders those sequences invisible" and lets a browser refuse characters that "present spoofing risks";[1] Chromium's guidelines list the same groups.[2] A path of exactly `/` with nothing after it is not shown.

**D10. The field is laid out left to right, always.** An address is read from the left whatever language the interface is in.[1] If anything after the host contains a character of a right-to-left script once D9 has been applied, the resting form shows `/…` in place of everything after the host; the URL Standard advises showing only the host in that case, because the two directions together can make a path look like a host.[1] The focused form is not affected, because it shows the path in its coded form (D13).

**D11. Addresses that are not web addresses** are shown like this in the resting form:

| Kind | Shown | Strong | Why |
| --- | --- | --- | --- |
| `file:` | The whole address, scheme included: `file:///home/ana/notes/draft.html`. No "Not secure" label: there is no connection. | Nothing | A file has no site. |
| Our own pages | An `about:` address with one word: `about:settings`, `about:history`. The scheme is a neutral one, so no name of ours is in it. | All of it | The page is the browser's. A web page must not be able to open one or put one in a frame, apart from `about:blank`. It is in the strong colour and the regular face, not bold: there is no site name to tell apart. |
| The new tab page | Nothing, in either form. The field is empty, with the placeholder "Search or enter an address", and has focus ([section 5.5 of the UX direction](../ux-direction.md#55-the-new-tab-page)). | | The person is about to type. |
| `about:blank` | `about:blank` | All of it | |
| `data:` | `data:`, the media type, and `…`: `data:text/html,…`. Never the content. | `data:` | The content is written by whoever made the address and can spell out another site's address.[16] |
| `blob:` made by a web page | `blob:`, then the address of the page that made it, by the rules above, then `/…`: `blob:example.org/…` | The site name of the page that made it | A blob address carries the address of its maker, and belongs to it.[19][2] If the maker's address is `http:`, the "Not secure" label is shown. |
| `blob:` with no maker's address | `blob:…` | `blob:` | |
| A page of ours shown because a load failed | The address that failed, by the rules above | As for that address | So that the person can see and correct what they asked for. |

What the site button shows for each of these is for #75.

**D12. One line, cut with care.** The field never wraps. `…` marks every cut. When the resting form does not fit:

1. The end is cut first: the fragment, the query and the path go, from the right. The host and the port are never cut from the right.
2. If the host, the port and `/…` do not fit, everything after the port is left out, and labels are taken from the front of the host, one whole label at a time, with `…` in their place: `…session.login.evil.test`. Both the URL Standard and Chromium's guidelines ask for the front to go first, so that `example.com.evil.test` can never be shown as `example.com.…`.[1][2]
3. The site name stays whole.[1]
4. Only if the site name alone does not fit is its first label cut, in the middle, keeping its beginning, its end and the public suffix: `not-really-ex…ation-centre.com`. Cutting at either end would show a different name with nothing to say so. If the public suffix alone is wider than the field, the whole name is cut in its middle, so that its end is still seen. In a field too narrow even for the two ends of the name and the port, the front of the name goes (`…t:8188`), then the port is cut, with the mark (`…t:81…`), and the end of the name goes last: nothing is clipped without a mark.
5. A `file:` address is cut in the middle, keeping `file:///` and the name of the file. Its query and fragment are cut first: they are no part of the name.
6. An `about:` address is cut at its end only and always begins with `about:`; its query and fragment are dim. Whoever wrote it chose the letters after the scheme, so no later part of it may stand for the whole.

**The field's width (the second part of D12).** The field is kept at least 24 characters wide, which is about 200 pixels, down to the least width of the window, which is 600 pixels; the window is not made narrower than that. When the room is short, things give way in this order, and nothing else does:

1. **The downloads button loses its words** ([DL5](downloads.md)): it keeps its line, its share ("45%") and its name for a screen reader.
2. **What stands beside the site button gives way as PI8 says** ([permission questions](permission-prompts.md)): the question's label first, then the long words of the other labels become short ones. The number and "Not secure" never go.
3. **The address is cut** as D12.1 to D12.6 say.

Back, Forward, Reload, the site button, the star, the zoom button, the downloads button and the menu button are never left out, never moved to a second row and never cut off at the window's edge, at 600 pixels and above: a button that is not there cannot be found by someone who does not know where it went. The toolbar is one row at every width. The 200 pixels at 680 and the buttons whole at 600 are the figures that the mending of W1 of #472 is held to (pull request [#481](https://github.com/Preckster/project-sisu/pull/481) keeps about 345 pixels at 680 and was tried down to 600 with nothing cut off); they stay judgements until [#82](https://github.com/Preckster/project-sisu/issues/82) settles the sizes of the whole palette.

**D13. The focused form is the whole address, exactly as it will be loaded.** It has the scheme, the host (shown by D5 and D6), the port by D8, and the path, query and fragment in their coded form, with nothing decoded, so that copying and pasting gives the same address back. It has no user name or password (D3). The "Not secure" label stays where it is. Chrome's field shows at most 32 kB of an address;[2] ours holds at most 32,768 characters, and says so in the line under the field if an address is longer: "This address is too long to show in full."

**D14. Letters must be tellable apart.** The field's typeface is one in which `0` and `O`, and `1`, `l` and `I`, differ. A character the typeface cannot draw is drawn as a visible box, never as nothing: Chromium's guidelines warn that a missing glyph which draws as a blank opens the way to a forged address.[2]

**D15. Unsubmitted text is not drawn as an address.** When focus leaves the field with unsubmitted text, the text stays, so that work is not lost, but no part of it is strong, and the "Not secure" label and the site button go on describing the page that is on screen. Any load in that tab replaces it. Each tab keeps its own.

**D16. Nothing a page writes appears in the field** except its address: not its title, not a name it gives itself, not its icon.

### 3.3 The look-alike check (D6)

A label that the parser gives as `xn--…` is shown in its own script only if every test below passes. The tests are a subset of the ones Chrome and Firefox publish, and test f is a simpler form of Chrome's.[3][4] They use two data files of Unicode Technical Standard 39:[5] the list of characters allowed in identifiers, and the table of look-alikes, from which the standard builds a "skeleton" of a string (its letters replaced by the plainest letters they look like).

| Test | The label is shown as `xn--…` if | Catches |
| --- | --- | --- |
| a | it cannot be decoded without error (the URL Standard's "domain to Unicode")[1] | broken labels |
| b | any character is not on the list of characters allowed in identifiers[5] | emoji, symbols, invisible characters |
| c | its characters are not all from one script, with these exceptions: Latin with Han, Hiragana and Katakana; Latin with Han and Bopomofo; Latin with Han and Hangul. This is the standard's "Highly Restrictive" level.[5] Digits and the hyphen belong to every script. | a Cyrillic or Greek letter among Latin ones[3] |
| d | it has digits from more than one numbering system[3] | look-alike digits |
| e | the same combining mark comes twice in a row[4] | marks stacked to hide one |
| f | it has no Latin letter, and its skeleton is made only of ASCII letters, digits and hyphens; unless the last label of the host is in the same script as this label | a whole word written in another script's look-alikes of Latin letters, such as `аррӏе` in Cyrillic |

A label that does not start with `xn--` is ASCII and is shown as it is.

### 3.4 Worked examples

The outcomes below were produced by a small model of rules D3 to D13, run on 10 December 2026 with Node 22.23.3 (whose address parser follows the same URL Standard as the `url` crate), the engine's own copy of the Public Suffix List, and version 18.0.0 of the Unicode security data. The model and its output are in [address-field/model](address-field/model/README.md). It is a throwaway: these tables become unit tests ([section 9.5](#95-t5-the-tables-of-this-document-as-unit-tests)), those tests are the real check, and the model goes when they exist. "30 wide" is the resting form in a field 30 characters wide, given only where it differs.

**Ordinary and long addresses**

| # | Address loaded | Resting form | Strong | 30 wide | Rules |
| --- | --- | --- | --- | --- | --- |
| 1 | `https://example.org/guide/start` | `example.org/guide/start` | `example.org` | | D4, D7 |
| 2 | `https://www.example.co.uk/` | `www.example.co.uk` | `example.co.uk` | | D5, D7, D9 |
| 3 | `https://example.org:8443/x` | `example.org:8443/x` | `example.org` | | D8 |
| 4 | `http://example.com/` | Not secure `example.com` | `example.com` | | D4 |
| 5 | `https://shop.example.org/catalogue/garden/tools/spades-and-forks/stainless-steel-digging-spade-with-ash-handle?colour=green&size=large&ref=newsletter-2026-12#reviews` | the same without `https://`, cut at the right edge of the field | `example.org` | `shop.example.org/catalogue/ga…` | D12.1 |
| 6 | `https://de.wikipedia.org/wiki/Z%C3%BCrich` | `de.wikipedia.org/wiki/Zürich` | `wikipedia.org` | | D9 |
| 7 | `https://[2001:db8::1]:8443/` | `[2001:db8::1]:8443` | `[2001:db8::1]` | | D7, D8 |

**Misleading addresses**

| # | Address loaded | Resting form | Strong | 30 wide | Rules, and what they prevent |
| --- | --- | --- | --- | --- | --- |
| 8 | `https://example.com.evil.test/login` | `example.com.evil.test/login` | `evil.test` | (at 20 wide: `…com.evil.test`) | D7: `example.com.` is dim. D12.2: never `example.com.…` |
| 9 | `https://www.example.com.evil.test/` | `www.example.com.evil.test` | `evil.test` | | D5, D7 |
| 10 | `https://example.com.account.security.verification.session.login.evil.test/signin` | the host whole, then `/signin` | `evil.test` | `…session.login.evil.test` | D12.2: a long host cannot push the site name out of view |
| 11 | `https://example.com@evil.test/` | `evil.test` | `evil.test` | | D3: `example.com` was a user name. The focused form is `https://evil.test/` |
| 12 | `https://example.com:login@evil.test/account` | `evil.test/account` | `evil.test` | | D3 |
| 13 | `https://example.com%2Flogin@evil.test/` | `evil.test` | `evil.test` | | D3: a coded `/` in the user name does not help |
| 14 | `https://evil.test/https://example.com/login` | `evil.test/https://example.com/login` | `evil.test` | `evil.test/https://example.com…` | D7: an address in the path is dim, and comes after the strong name |
| 15 | `https://example.com-account-security.test/` | `example.com-account-security.test` | `com-account-security.test` | `…com-account-security.test` | D7: the site is `com-account-security.test`, and the emphasis says so |
| 16 | `https://example-com-account-security.test/` | `example-com-account-security.test` | all of it | `example-com-…unt-security.test` | D12.4. The rules can do no more: this is one registered name ([section 3.5](#35-what-these-rules-cannot-do)) |
| 17 | `https://not-really-examplecorp-secure-account-verification-centre.com/` | the host whole | all of it | `not-really-ex…ation-centre.com` | D12.4: never `…centre.com` or `not-really-examplecorp…` |
| 18 | `https://evil.test/login%20%20%20%20%20%20%20%20%20%20%20%20example.com` | unchanged after `evil.test` | `evil.test` | `evil.test/login%20%20%20%20%2…` | D9: spaces stay coded, so they cannot push text to the right or make a gap |
| 19 | `https://evil.test/%E2%80%AEmoc.elpmaxe//:sptth` | unchanged after `evil.test` | `evil.test` | `evil.test/%E2%80%AEmoc.elpmax…` | D9: the mark that reverses the direction of text stays coded, so nothing is shown backwards |
| 20 | `https://evil.test/%F0%9F%94%92%20example.com` | unchanged after `evil.test` | `evil.test` | `evil.test/%F0%9F%94%92%20exam…` | D9: a padlock emoji stays coded, so it cannot pass for a sign of ours |
| 21 | `https://evil.test/example.com%E2%81%84login` and `…%EF%BC%8Flogin` | unchanged after `evil.test` | `evil.test` | | D9: characters that look like `/` stay coded |
| 22 | `http://3232235777/` | Not secure `192.168.1.1` | `192.168.1.1` | | D5: a number is shown as the address it is |
| 23 | `http://0x7f.1/` | Not secure `127.0.0.1` | `127.0.0.1` | | D5 |
| 24 | `data:text/html,<h1>https://example.com/login</h1>` | `data:text/html,…` | `data:` | | D11: the content is not shown |

**Internationalised names**

| # | Host, as written | As the parser gives it | Shown as | Test of D6 | Note |
| --- | --- | --- | --- | --- | --- |
| 25 | `bücher.example` | `xn--bcher-kva.example` | `bücher.example` | passes | One script. Typing either form loads the same site |
| 26 | `日本語.jp` | `xn--wgv71a119e.jp` | `日本語.jp` | passes | |
| 27 | `пример.рф` | `xn--e1afmkfd.xn--p1ai` | `пример.рф` | passes | Cyrillic throughout |
| 28 | `сор.рф` | `xn--n1aeb.xn--p1ai` | `сор.рф` | passes | Every letter looks Latin, but the last label is Cyrillic too: the exception in test f |
| 29 | `аррӏе.com`, five Cyrillic letters (U+0430, U+0440, U+0440, U+04CF, U+0435) | `xn--80ak6aa92e.com` | `xn--80ak6aa92e.com` | fails f | It would read as "apple". The example is Chromium's[3] |
| 30 | `ѕсоре.example`, five Cyrillic letters | `xn--e1argc3h.example` | `xn--e1argc3h.example` | fails f | It would read as "scope". The label is Mozilla's example[4] |
| 31 | `pаypal.com`, whose second letter is Cyrillic U+0430 | `xn--pypal-4ve.com` | `xn--pypal-4ve.com` | fails c | Two scripts in one label |
| 32 | `🔒.evil.test` | `xn--lv8h.evil.test` | `xn--lv8h.evil.test`, with `evil.test` strong | fails b | Only the failing label is coded |
| 33 | `ｅｘａｍｐｌｅ.com`, in full-width letters | `example.com` | `example.com` | not needed | The parser has already made it plain ASCII; it is `example.com` |
| 34 | `googlé.com` | `xn--googl-fsa.com` | `googlé.com` | passes | **Not caught.** See [section 3.5](#35-what-these-rules-cannot-do) |
| 35 | `https://example.org/%D8%B5%D9%81%D8%AD%D8%A9` (a path in Arabic) | | `example.org/…` | | D10. The focused form shows the coded path |

**Other kinds of address**

| # | Address loaded | Resting form | Strong | 30 wide | Rule |
| --- | --- | --- | --- | --- | --- |
| 36 | `file:///home/ana/notes/2026/address-field/drafts/second/draft.html` | the whole address | nothing | `file:///home/ana/n…/draft.html` | D11, D12.5 |
| 37 | `about:settings` | `about:settings` | all of it | | D11 |
| 38 | `about:blank` | `about:blank` | all of it | | D11 |
| 39 | `about:newtab` | (empty, with the placeholder) | | | D11 |
| 40 | `blob:https://example.org/3f1c6b1e-8a52-4d0e-9f0b-2f6a1c7d9e10` | `blob:example.org/…` | `example.org` | | D11 |
| 41 | `blob:null/3f1c6b1e-8a52-4d0e-9f0b-2f6a1c7d9e10` | `blob:…` | `blob:` | | D11 |

### 3.5 What these rules cannot do

- **They cannot tell a dishonest name from an honest one.** `example-com-account-security.test` (example 16) is one registered name, shown in full and strong. No rule about display can know that it does not belong to the people it imitates. Chromium's guidelines put this outside what a display can solve.[2]
- **A Latin letter with an accent passes.** `googlé.com` (example 34) is all Latin and is shown as written. Chrome catches this case by comparing against a list of well-known sites.[3] We have no such list, and deciding which sites are "well known" is not a small matter. The algorithm Mozilla documents for Firefox has no such comparison either.[4]
- **Test f will sometimes code an honest name:** a word in Cyrillic or Greek made only of letters that look Latin, under an ending that is not in that script. Chrome avoids some of these with a list of country endings where Cyrillic is usual;[3] we start without one. The algorithm Mozilla documents has no test of this kind at all, and says that it "permits whole-script confusables".[4] Erring towards the coded form is the safe side, and it is unkind to those names.
- **Look-alikes within ASCII remain:** `rn` beside `m`. D14 helps with `0` and `1`, not with this.
- **Nobody who reads a right-to-left script has looked at D10.**

### 3.6 Beside the other browsers

"(seen)" means seen running on 10 December 2026 and written down in [observations.md](observations.md).

| Question | What others do | Ours |
| --- | --- | --- |
| Which part stands out? | Firefox draws the site's name darker than the rest (seen). Chromium's guidelines recommend highlighting only the registrable domain, and note that Chrome's own field did not do so when they were written.[2] Safari shows only the domain name unless "Show full website address" is chosen.[20] Zen shows the site's name only (seen). | The site name is strong and the whole address is there (D7). |
| Is any label hidden? | Chrome often removes `www` and `m`.[2] | None (D5). |
| Is `https://` shown? | Firefox shows the address without it (seen). | Not in the resting form (D4). |
| How is a page without encryption marked? | Chrome: "Not secure".[22] | The same words (D4). |
| Look-alike letters? | Chrome and Firefox each decide, label by label, between the name's own script and the `xn--` form.[3][4] | The same, with fewer tests (D6). |
| A long host? | The URL Standard and Chromium's guidelines: cut from the front, keep the registrable domain.[1][2] | The same, and a stated last resort (D12). |

## 4. What the field suggests

```text
+------------------------------------------------------------------------------+
|  <   >   R  | (S) rust bo_                                       |        =  |
+------------------------------------------------------------------------------+
               | Enter: search with Example Search for "rust bo"                |
               |----------------------------------------------------------------|
               | The Rust Book           doc.rust-lang.org/book   Switch to tab |
               | Rust by Example         doc.rust-lang.org/rust-…      Bookmark |
               | Rust book reviews       example.org/reviews/rust       History |
               +----------------------------------------------------------------+
```

The titles, addresses and the name "Example Search" in this drawing are made up to show the layout.

### 4.1 The rules

**G1. By default, suggestions come from three places, all on the computer:** the tabs that are open, the bookmarks, and the history. Nothing else: no list of popular sites, no separate store of earlier searches (an earlier search comes back as the history entry of its results page), no suggestions from the engine unless the switch of [section 6](#6-the-switch-for-suggestions-from-the-search-engine) is on, nothing sponsored, and no row that sends the text to an assistant.

**G2. Building the list causes no network request.** Not for the rows, and not for their icons, which come only from a store on disk that page visits fill; a row with no stored icon shows a plain shape. No name is looked up and no connection is opened in advance for a row or for the text typed. Other browsers do some of this to save time: Chrome "may preconnect to your default search engine in the background",[10] and Firefox opens connections ahead of time when a person starts to search in its Search Bar.[17] Ours does not ([principle 4 of the UX direction](../ux-direction.md#51-principles)).

**G3. The panel opens when the text changes by typing or pasting and is not empty.** Giving the field focus does not open it: nothing of the person's history appears on screen because they clicked. It closes when the text becomes empty, on Escape, when a row is chosen, and when focus leaves the field.

**G4. A page matches when every word typed is found in it.** The text is split at spaces. A tab, bookmark or history entry matches when each piece is found, ignoring case, in its title or in its address in the resting form. Firefox matches in much the same way.[7]

**G5. Seven rows at most, under the Enter line.** Firefox shows up to ten.[9] Seven is a judgement, not a finding: each row is something to read or to hear, and the list does not scroll. In a window too low for seven, fewer are shown, history rows going first.

**G6. A fixed order by kind:**

| Order | Kind | At most | Why here |
| --- | --- | --- | --- |
| 1 | Open tabs | 2 | Going to a tab that is already open avoids a second copy of the page. |
| 2 | Bookmarks | 2 | The person chose to keep these. |
| 3 | History | 3 | The largest and least chosen set. |

Places that one kind does not use go to history first, then bookmarks, then tabs. With the switch of section 6 on, the limits are 1, 1 and 2, and up to 3 suggestions from the engine come last.

Firefox instead ranks bookmarks, history and tabs together by one score, and by default puts the engine's suggestions above them.[9] A fixed order is easier to predict, to describe and to test; whether it finds the wanted page as quickly is a question for the usability test of #81.

**G7. Within a kind,** rows are ordered by where the first word typed is found: at the start of the host (not counting `www.`) first; then at the start of a word of the title or of a part of the path; then anywhere else. Ties are broken for tabs by the tab used most recently; for bookmarks by the one visited most recently, then the one added most recently; for history by the number of visits in the last 90 days, then by the most recent visit. A last tie is broken by the address, in character order, so that a test always gets the same list. Firefox's measure of "how frequently and how recently a page is visited" is the model for the history order.[9] The 90 days are a starting value.

**G8. A page appears once,** under the first kind in G6's order that has it. Two addresses that differ only in the fragment are the same page here. The active tab is never offered as a tab to switch to.

**G9. Every row says in words what kind it is,** at its right-hand end: **Switch to tab**, **Bookmark**, **History**, or **Suggestion from** and the engine's name. Each kind also has its own icon shape. The words are always there; the icon and the colour are extra.[13] Firefox marks a bookmark with a star and an open tab with the words "Switch to Tab".[7]

**G10. A row shows a title and an address.** The address follows the rules of section 3: no scheme, no user name, the site name strong, cut by D12. A title is cut at its end with `…`. A row whose page was not encrypted says "Not secure" before its address.

**G11. Rows do not move once shown.** For one text, the rows from the computer are drawn together and stay in place. Suggestions from the engine, when the switch is on, are added below them when they arrive.

**G12. The list never holds up typing.** A character appears in the field at once; the list follows.

### 4.2 The Enter line, and what happens with no match

The first line of the panel is not a suggestion. It says what Enter will do with the text as it stands:

| The text is | The Enter line reads |
| --- | --- |
| An address ([section 5](#5-what-enter-does-an-address-or-a-search)) | Enter: go to `example.org/guide`, with the address drawn by the rules of section 3 |
| An address from which a user name was removed (S4) | Enter: go to `evil.test`. The part before @ is a user name, not the site. It will not be sent. |
| Anything else | Enter: search with Brave Search for "rust bo" (the name is that of the engine that is set; Brave Search by default). The line "Enter: choose a search engine to search for …" for the case of no engine is withdrawn (changed by decision 2 of the UX direction). |
| A script (S3) | The address field does not run scripts. |
| A kind of address the browser cannot open (S5) | This browser cannot open `ftp` addresses. |
| A row is highlighted | Enter: switch to the tab "The Rust Book", or Enter: go to `doc.rust-lang.org/book` |

Firefox has a first result with the same purpose.[9]

**When nothing matches, the panel shows the Enter line and no rows.** There is no "no results" row and no empty box. The person still sees the thing that matters: whether Enter will go somewhere or send the text to a search engine.

The Enter line can be clicked, and does what Enter does.

### 4.3 Removing a suggestion

With a history row highlighted, Shift+Delete removes that page from history, and the row goes. Firefox and Chrome use the same keys.[14][15] The row also has a small "Remove from history" button, shown when the row is highlighted or under the pointer, at least 24 by 24 pixels.[13] On a bookmark or tab row the keys do nothing: a bookmark is removed where bookmarks are managed, not by a slip in a list.

### 4.4 Private windows

- In a private window, rows come from the bookmarks, the history of ordinary windows, and the tabs open in private windows and ordinary ones.
- In an ordinary window, a private tab is never offered.
- Nothing typed in a private window is kept.
- Suggestions from the engine are never asked for from a private window, whatever the switch says (W8). Firefox has a separate setting for this.[8]

### 4.5 Left out on purpose

| Left out | Why | Revisit |
| --- | --- | --- |
| Completing the address inside the field as the person types | Enter would go to something that was not typed; it is hard to make clear to a screen reader and with an input method. | After #81 |
| The field's text changing as the highlight moves down the list | The typed text stays where it can be seen and corrected; one thing changes at a time. The cost: a suggested address cannot be taken into the field to be edited. | After #81 |
| A list on focus, before anything is typed | G3. | After #81 |
| Adding `www.` and `.com` with a key | It guesses a site that the person did not name. | #73 may give the key another meaning |
| Suggestions from anywhere else: popular sites, the clipboard, an assistant | G1. | Not planned |

### 4.6 As built

**As built (issue [#551](https://github.com/preck-dev/project-sisu/issues/551)).** The panel is made by `preck/shell/src/suggest.rs` and drawn by `suggest_view.rs`; Enter reads the text with `read_typed` of `address.rs`, which has the table of section 5.2 as its test. Test T1 of section 9.1 is `preck-shell --check-typing`, run under `strace` by the Linux check with two controls. The design of the main window changes these points:

- A row has the icon of its site at its start where one is at hand. There is no store of icons on disk yet, so only a row of an open tab has one; every other row has a plain shape, one for each kind (G2, G9).
- The panel is as wide as the field. The line that Enter is about has a face of its own; a highlighted row has the ring as well (A8).
- A line of the panel acts when the mouse button or the finger lifts, as rows do in the rest of the window (issue #768). The panel stays while a press that began in it lasts, although that press takes the keyboard from the field.
- The panel has the face of the menu: the window's colour and an edge. The design's soft shadow is not drawn, for the reason the menu has none: the software renderer lays it over the panel again with each redraw.

What is not built: the switch of section 6 and the rows from the engine; the part of test T1 that fails on any local socket path that is not on a short list (the check looks for the two name services only); Alt+Enter, and a middle click or a click with Ctrl on a row (they open in this tab); the "Remove from history" button (Shift+Delete removes); private windows, which the browser does not have; the direction of the field following the first letter typed. The half second of A5 is counted from the last change of the text. The line that A6 puts under the field is, while the panel is open, the Enter line.

## 5. What Enter does: an address or a search

### 5.1 The rules

They are tried in order, and the first that applies decides. None of them uses the network: whether a word is a machine on the local network is not looked up.

**S1. Tidy the text.** Control characters, which include the line breaks of pasted text, are removed, and spaces at both ends are dropped. If nothing is left, Enter does nothing and there is no panel.

**S2. A leading `?` always searches** for the rest of the text. This is the way out when a rule below guesses wrong. Firefox uses the same character.[14] A `?` with nothing after it does nothing.

**S3. `javascript:` is never run and never searched for,** in any mix of capitals. The Enter line says so.

**S4. A full address is an address.** That is: text that starts with `http://`, `https://` or `file://`; or `about:` and one word; or `data:`; and that the parser accepts. A user name and password in it are removed before it is loaded, and the Enter line says so ([section 4.2](#42-the-enter-line-and-what-happens-with-no-match)). They are not sent, not put in history, and not shown (D3).

**S5. An address of a kind the browser cannot open is refused, not searched for.** That is: any other `scheme://`, and text that starts with `ftp:`, `mailto:`, `tel:`, `sms:`, `magnet:`, `ws:`, `wss:`, `irc:`, `ssh:`, `git:` or `view-source:`. The Enter line says which kind. An address pasted by mistake is then not sent to a search engine.

**S6. The full path of a file is a `file:` address:** `/home/ana/page.html`, `C:\Users\ana\page.html`.

**S7. Text with a space in it, or with an `@` before the first `/`, is a search.** The second catches e-mail addresses.

**S8. Otherwise the text is tried as a host,** by giving `https://` and the text to the parser. If the parser accepts it:

| | The host is | Then |
| --- | --- | --- |
| a | four numbers with dots between them (`192.168.1.1`), or an IPv6 address in square brackets | An address, loaded with `http://` |
| b | any other host that the parser reads as a number | A search. The parser reads `2026`, `1.5` and `0x7f.1` as numeric addresses; a person typing them does not mean that. |
| c | `localhost`, or a name ending in `.localhost`, `.local`, `.internal`, `.test` or `.home.arpa` | An address, loaded with `http://`: such names are on the person's own machine or network, which seldom has a certificate |
| d | two labels or more, the last of which is a top-level ending on the Public Suffix List (a country that is on it only with a wildcard, such as `*.np`, counts), or is `example` or `invalid` | An address, loaded with `https://`. Firefox uses the same list for this.[9] |
| e | one word, followed by `/` or by `:` and a port number | An address, loaded with `http://`: this is how to reach a machine by its bare name |

**S9. Everything else is a search.**

**The field adds `https://` and never falls back to `http://` by itself.** If nothing answers with encryption, the page that says so offers the unencrypted address as a choice. Its wording belongs to #77.

After Enter, focus moves to the page.

### 5.2 Worked examples

From the same model as section 3.4.

| Typed | Result | Rule |
| --- | --- | --- |
| `rust programming` | search | S7 |
| `example.org` | `https://example.org/` | S8d |
| `EXAMPLE.org/Path` | `https://example.org/Path` | S8d |
| `example.org:8443/x` | `https://example.org:8443/x` | S8d |
| `bücher.example` | `https://xn--bcher-kva.example/`, shown as `bücher.example` | S8d, D6 |
| `social.example/@ana` | `https://social.example/@ana` | S8d: the `@` comes after a `/` |
| `www.example.gov.np`, `example.com.bd` | `https://www.example.gov.np/`, `https://example.com.bd/` | S8d: the list has `*.np` and `*.bd` |
| `localhost:8000` | `http://localhost:8000/` | S8c |
| `printer.local` | `http://printer.local/` | S8c |
| `192.168.1.1:8080/admin` | `http://192.168.1.1:8080/admin` | S8a |
| `[::1]:3000` | `http://[::1]:3000/` | S8a |
| `2026`, `1.5`, `0x7f.1`, `3232235777` | search | S8b |
| `readme.md`, `rust.rs` | `https://readme.md/`, `https://rust.rs/` | S8d: `md` and `rs` are country endings. `? rust.rs` searches |
| `index.html`, `node.js`, `a.b` | search | S9: `html`, `js` and `b` are not endings on the list |
| `intranet` | search | S9 |
| `intranet/`, `intranet:8080` | `http://intranet/`, `http://intranet:8080/` | S8e |
| `c++`, `define:rust`, `what is 2+2` | search | S9, S9, S7 |
| `user@example.org` | search | S7 |
| `? example.org` | search for `example.org` | S2 |
| `https://example.org/a b` | `https://example.org/a%20b` | S4 |
| `https://example.org is down` | search | S4 does not apply (the parser refuses it), then S7 |
| `https://example.com@evil.test/` | `https://evil.test/`, user name removed | S4 |
| `about:settings` | `about:settings` | S4 |
| `data:text/html,<p>hi</p>` | the same | S4 |
| `/home/ana/page.html` | `file:///home/ana/page.html` | S6 |
| `C:\Users\ana\page.html` | `file:///C:/Users/ana/page.html` | S6 |
| `javascript:alert(1)`, `JaVaScRiPt:alert(1)` | refused | S3 |
| `ftp://example.org/`, `mailto:ana@example.org` | refused, with the kind named | S5 |
| two pasted lines, `example.org` and `/second line` | search for `example.org/second line` | S1, S7 |
| three spaces | nothing | S1 |

The address reader of the minimal window (`preck/shell/src/address.rs` in pull request #64, as it stood on 10 December 2026, not yet merged) follows an earlier, shorter form of these rules. Its code was read, not run. It differs in three places that matter once there is a search: it takes whatever the parser reads as a numeric address, which by the URL Standard includes `2026` (S8b); it takes any ending of two letters or more as a real one, so `index.html` is loaded (S8d); and it has no rule for `@`, so `ana@example.org` is loaded as a site with a user name (S7).

### 5.3 The engine is a setting

- **`search.engine`** names the engine. It is **Brave Search** (changed on 1 January 2027, issue #2711) until the person changes it in Settings, under Search (#79), and it is never empty (changed by decision 2 of the UX direction). The earlier text allowed it to be empty and left the default to [decision 2](../ux-direction.md#7-decisions-for-the-owner), then unanswered.
- **An engine is four things:** a name to show; a search address with one place for the text; optionally a suggestion address with one place for the text; and one honest line about it for the list in which a person chooses. Both addresses must be `https:`. An engine with a suggestion address that is not `https:` is treated as having none.
- **The list of engines is a file in the repository,** reviewed like code. No entry carries a code that identifies this browser, a partner or an installation.
- **Brave Search's entry,** the default (changed on 1 January 2027, issue #2711), has the search address `https://search.brave.com/search` with the text in the parameter `q`, and no suggestion address.
- **Qwant's entry** has the search address `https://www.qwant.com/` with the text in the parameter `q`, and the suggestion address `https://api.qwant.com/api/suggest/` with the fixed parameter `client=opensearch` and the text in `q`.[23] Firefox's entry for Qwant has the same two addresses, with a partner code added to the search address;[23] ours has no partner code (above, and section 5.5) (changed by decision 2 of the UX direction). Section 6.4 says what is known about the suggestion address.
- **The other engines on the list,** what is said of each and how each gets its privacy level are in [search-engines.md](search-engines.md) (issue #2666). Of the others, none has a suggestion address yet.

### 5.4 There is always an engine

This section replaces "When no engine is chosen" (changed by decision 2 of the UX direction). Brave Search is set when the browser is first started (changed on 1 January 2027, issue #2711), and the person is not asked to choose. Text that is not an address is searched for with it from the first Enter. The person changes the engine in Settings, under Search (#79), from a list in which each engine has one honest line about it. That is the only place: the welcome page has no choice of engine (section 5.13 of the UX direction), and no panel under the field offers one.

Withdrawn by the same decision: the state with no engine chosen, the Enter line "Enter: choose a search engine to search for …", the small panel under the field with a list of engines, and the same list on the welcome page.

### 5.5 What a search sends

A search is one ordinary page load: the engine's search address with the text in its place. Nothing else is added: no code that names this browser's maker or a partner, no identifier, no location, no count of what was typed. The engine learns what any site learns from a visit: the text, the IP address, and what the browser tells every site about itself. Its cookies apply as on any visit to it.

## 6. The switch for suggestions from the search engine

### 6.1 Where it is

In Settings, under Search (#79), beside the engine. It is not on the welcome page, which has no choice of engine and lists only two optional things of its own (bookmarks, the default browser; [section 5.13 of the UX direction](../ux-direction.md#513-first-run)) (changed by decision 2 of the UX direction). It is not asked about in the panel under the field, and not asked again: [section 5.12 of the UX direction](../ux-direction.md#512-updates-and-attention) lists the times the browser speaks first, and this is not one of them.

The setting is **`search.suggestions`**, off by default, and it stays off until the person turns it on (changed by decision 2 of the UX direction).

### 6.2 The wording

```text
 Show suggestions from Example Search as you type                    [ Off ]
 Each letter you type in the address field is sent to Example Search
 as you type it, before you press Enter.
 What is sent  >
```

- The label and the sentence are those of [section 5.4 of the UX direction](../ux-direction.md#54-the-address-field), with the engine's name in place of "your search engine": that of the engine that is set ("Example Search" stands for it here).
- The switch shows its state in a word, "Off" or "On", not by colour alone.[13]
- "What is sent" opens these two paragraphs:

  > **Sent to Example Search:** the text in the address field, each time it changes while you type. As with any connection, Example Search also sees your IP address and the name and version of this browser.
  >
  > **Not sent:** cookies, or anything else that identifies you or this copy of the browser; the page you are on; your history, bookmarks or open tabs; anything you type in a private window; text that looks like an address or the path of a file, from its first dot, slash or colon on; text with an @ sign in it; text you paste, until you type after it.

- With an engine that has no suggestion address, the switch cannot be turned on, and says why: "Example Search does not offer suggestions." The earlier line for the case of no engine, "Choose a search engine first.", is withdrawn (changed by decision 2 of the UX direction).
- Changing the engine turns the switch off, and the setting says so: "Turned off because the search engine changed." Agreeing to send what is typed to one engine is not agreeing to send it to another.

The words are proposals in plain language. The tone of voice is the owner's; a change of words must not change what they state.

Mullvad Browser leaves such suggestions off for the reason the sentence gives.[11] Firefox describes its own setting in nearly the same terms: "the text you type is sent to your default search engine".[8]

### 6.3 What is sent when it is on

**W1. One kind of request:** an HTTPS GET to the engine's suggestion address, with the text of the field in its place. Nothing else is sent by this feature.

**W2. When:** when the text has changed by typing and has then stayed the same for 150 milliseconds. No connection to the engine is opened before there is text to send. The 150 milliseconds are a starting value; the aim is fewer requests, and the sentence of 6.2 stays true at any value.

**W3. What the request carries:** the text; and what no request can do without, the IP address and the browser's honest name and version in the `User-Agent` header.

**W4. What it does not carry:** no `Cookie`, `Referer`, `Origin` or `Accept-Language` header; no identifier of the person, the installation or the session; no address or title of any page; no location.

**W5. Kept apart from pages.** Suggestion requests have their own connections, an empty store of cookies that is never written to, and no cache, so that the engine cannot join them to the person's ordinary visits by anything but the IP address. Chrome, by contrast, sends cookies with these requests.[10]

**W6. Nothing is sent for text that is an address or may be one in the making:** text that section 5 reads as an address, a file path, a script or a kind of address the browser cannot open; text with no space in it that has a dot, a slash or a colon; text with an `@` anywhere in it; text longer than 100 characters. So of `example.org`, typed letter by letter, the engine is sent `e` to `example` and nothing from the dot on. It cannot be less: until the dot, nothing tells a name from a word. Chrome holds back similar kinds of text.[10]

**W7. Pasted text is not sent until the person types after it.** Pasting is how a password or a token most often gets into this field by mistake.

**W8. Nothing is sent from a private window.**

**W9. Text still being composed in an input method is not sent** until it is committed to the field.

**W10. The answer is treated as plain text.** At most three suggestions are taken, each at most 100 characters, with control characters and direction marks removed; at most 64 kB of an answer is read. Each becomes a row labelled "Suggestion from" and the engine's name; choosing it searches for that text. The engine cannot put a picture, a link, an address to go to, or an advertisement into the list. An answer that arrives more than a second after its request, or for text that has since changed, is dropped. A failed request shows nothing and is not retried.

### 6.4 What Qwant's suggestion service receives

This section is new (changed by decision 2 of the UX direction). Nothing in it is said of Brave Search, the default since 1 January 2027 (issue #2711). With the switch on and Qwant as the engine, one request goes to Qwant's suggestion address for each time the text of the field has changed and then stayed the same for 150 milliseconds (W2). A person who types `rus` slowly causes these three, in this form (made up from the address in [23], not recorded from the browser):

```text
GET https://api.qwant.com/api/suggest/?client=opensearch&q=r
GET https://api.qwant.com/api/suggest/?client=opensearch&q=ru
GET https://api.qwant.com/api/suggest/?client=opensearch&q=rus
```

A person who types fast sends fewer: the text after each pause, not each key. What Qwant receives in each request:

| Qwant receives | Why |
| --- | --- |
| The text typed so far, in the parameter `q` (`r`, then `ru`, then `rus`), and nothing from the page, the history, the bookmarks or the open tabs | It is the purpose of the feature (W1, W6) |
| The fixed parameter `client=opensearch`, the same as in Firefox's entry for Qwant[23] | It is part of the address that Firefox ships; it is not a code for this browser or for a person. It is taken here to ask for the answer in the OpenSearch form; Qwant does not say so, and nothing was seen to confirm it (below) |
| The IP address of the computer, and the port it connects from | Every connection carries them |
| The browser's honest name and version in `User-Agent` (W3), and the headers any HTTPS request needs, such as `Host` and `Accept` | Every request carries them |
| No cookie, no `Referer`, `Origin` or `Accept-Language`, no identifier, no location (W4, W5) | The browser does not send them |

What Qwant does with it is Qwant's to say. Qwant has no statement about its suggestion service alone, as far as this document found (10 December 2026). Three of its general statements bear on it:

- Its privacy policy says Qwant "remains at all times your search engine that preserves your privacy, without targeted advertising or retention of your search history".[24]
- The same policy says that "we retain for three days the called URL and the request", for the supervision of its services and the diagnosis of incidents, and not to identify a person or build a profile.[24] **Our reading, not Qwant's statement:** the address of a suggestion request holds the typed text, so it is "the called URL", and the text typed so far is kept for three days. Whether the policy means the suggestion service is not said.
- For searches, the policy says Qwant may pass "The search keywords" and "The first three bytes of your IP address" to Microsoft, its partner for results and advertisements.[24] Whether text sent to the suggestion service is passed on in the same way is **not stated** and not known. Qwant's help page about searches names "Your search: the words you typed" and "Your IP address" as what it processes, and says its partners "may receive some technical data (your IP address, your query)".[25]

The sentence in the switch (6.2) does not claim more than the first two rows of the table: the text goes to Qwant, with the IP address and the name of the browser. Whether a link from "What is sent" to Qwant's privacy policy should be added is a question for the owner, since it names a company's own claims.

**What could not be seen.** On 10 December 2026 one plain GET to the suggestion address above, with `q=rus`, made once from the machine on which this document was written, was refused: HTTP status 403, with the body `{"status":"error","data":{"error_code":22}}`. So the form of Qwant's answer was not seen, W10 has not been tried against it, and it is not known whether Qwant allows a program like this browser to call that address, or on what terms. Qwant publishes no documentation of it that this document found, and a user of another browser writes that it "seems to be proprietary, and subject to payed licenses" (a forum post, hearsay, not confirmed).[26] Firefox, for its part, ships the address in its list of engines.[23] This is [follow-up 12](#12-proposed-follow-ups); nobody at Qwant has been contacted.

## 7. Keyboard, pointer and focus

### 7.1 Keys

These are the keys of the field. The whole table of commands and keys is #73's, and these rows go into it. They agree with [section 8, items 3 and 9, of the UX direction](../ux-direction.md#8-what-the-minimal-window-of-55-should-already-respect).

| Key | When | What it does |
| --- | --- | --- |
| Ctrl+L, Alt+D | Anywhere in the window | Focus the field and select all of its text. Firefox and Chrome use both.[14][15] |
| F6 | Focus is in the page | The same. From the field, F6 moves on to the page; Shift+F6 goes the other way. |
| A character, Backspace, Delete, paste | In the field | Change the text; the panel opens (G3) or its rows change. |
| Down, Up | The panel is open | Move the highlight one row. Down from the field highlights the first row; Up from the first row returns to the field with no row highlighted; Down from the last row does the same. The field's text does not change. The Enter line changes to say what Enter now does. |
| Down | The panel is closed and there is unsubmitted text | Open the panel. |
| Enter | In the field | Do what the Enter line says, in this tab, and move the keyboard into the page. Until the new page is there, the page still shown is given no keys. That press of Enter does nothing else: a tab that it brings forward is not given it, nor its release. |
| Alt+Enter | In the field | The same, in a new tab. Firefox and Chrome use this key for it.[14][15] |
| Escape | The panel is open | Close the panel. The typed text stays. |
| Escape | The panel is closed and there is unsubmitted text | Put back the address of the page and select it. |
| Escape | The field has focus and its text is unchanged | Stop the page loading, if it is loading. Otherwise, over a page of the web, move the keyboard into the page; on a new tab, nothing. |
| Shift+Delete | A history row is highlighted | Remove that page from history ([section 4.3](#43-removing-a-suggestion)). |
| Tab, Shift+Tab | In the field | Close the panel and move focus to the next or previous control. The text stays as unsubmitted text (D15). Tab never chooses a row. |
| Left, Right, Home, End, Ctrl+Left, Ctrl+Right, Ctrl+A, Ctrl+C, Ctrl+X, Ctrl+V, Ctrl+Z, Ctrl+Y | In the field | The ordinary editing keys of the system. A highlight in the list is dropped when the caret moves. |

Not given a meaning here, and left to #73: Ctrl+K, which Firefox and Chrome both list for starting a search, and Ctrl+E, which Chrome lists beside it;[14][15] Shift+Enter; Ctrl+Enter.

### 7.2 Focus

- **Focusing the field selects everything** and changes the resting form to the focused form. By keyboard, and by the first click.
- **A second click puts the caret where it lands.** A double click selects a word; a triple click selects all.
- **The selection made by focusing does not replace what the person last selected elsewhere** on systems that keep a "selection" clipboard (X11 and Wayland). Only a selection the person makes themselves does.
- **The focus ring is always visible** on the field,[13] and the panel hangs below the field, never over it, so the place where the person is typing is never covered.[13]
- **A new tab opens with focus in the field,** empty.
- **Typing in the field never reaches the page,** and a page cannot take focus away from the field or put text into it.
- **After Enter, focus is in the page.**
- **Clicking the page** closes the panel and takes focus; unsubmitted text is kept (D15).
- **Tab leaves the field in one press.** There is no trap: the list is reached with the arrow keys, not with Tab.[13]

### 7.3 Pointer

- A row under the pointer is marked, differently from the row highlighted by the keyboard. Moving the pointer does not change what Enter will do.
- A click on a row does what Enter would do with that row highlighted. A middle click, or a click with Ctrl held, does it in a new tab.
- Every row, the Enter line and the "Remove from history" button are at least 24 pixels high, and rows preferably 32.[13]

### 7.4 Text entry

- **Input methods.** While text is being composed, Enter, Escape and the arrow keys belong to the input method. The panel follows the committed text only. This needs trying with a real input method ([section 8, item 12, of the UX direction](../ux-direction.md#8-what-the-minimal-window-of-55-should-already-respect)).
- **Direction while typing.** The resting form is always left to right (D10). While the person types a search, the direction follows the first letter typed, so that a search in Arabic or Hebrew is written from the right. This has not been tried.
- **Paste.** Line breaks are removed and the lines joined (S1).

## 8. What a screen reader announces

How the interface reaches a screen reader at all is the question of #72, and is not settled. This section says what must be exposed, in the terms of the pattern that assistive tools already know for a text field with a list of suggestions: the combobox of the WAI-ARIA Authoring Practices, in the form it calls "list autocomplete with manual selection", where what the person typed stays the value unless they choose a row.[12] AccessKit, the library through which the browser's engine already hands over the tree of each page ([finding 1 of the UX direction](../ux-direction.md#9-findings-about-the-plan)), has roles of the same names: `EditableComboBox`, `ListBox`, `ListBoxOption` and `Status`.[21]

**A1. The field** has the role of an editable combobox and the name **Address**, the name already given in [section 8, item 7, of the UX direction](../ux-direction.md#8-what-the-minimal-window-of-55-should-already-respect) and expected by the trial of #72. Its value is the focused form of the address (D13), or the text being typed. Its hint is the placeholder, "Search or enter an address". It says whether the panel is open.

**A2. The field's description says in words what the colours say.** For a page: "Site: evil.test." and, where it applies, "Not secure. The connection to this site is not encrypted." So a person who cannot see the emphasis of D7 hears the site name by itself, before or after the address, as their screen reader orders it. For example 8 of section 3.4 a screen reader has: Address; the value `https://example.com.evil.test/login`; and the description "Site: evil.test."

**A3. The list** has the role of a list box and the name **Suggestions**. Each row is an option, with its place and the size of the list ("2 of 3"). Focus stays in the field; the highlighted row is reported as the field's active item, as the pattern describes.[12]

**A4. A row's name is its text in the order it is most useful to hear:**

| Kind | Name |
| --- | --- |
| Open tab | "Switch to tab: The Rust Book, doc.rust-lang.org/book". The kind comes first because Enter does something different here. |
| Bookmark | "Rust by Example, doc.rust-lang.org/rust-by-example, bookmark" |
| History | "Rust book reviews, example.org/reviews/rust, history" |
| From the engine | "rust book pdf, suggestion from Example Search" |

A row whose page was not encrypted has "not secure" before its kind. The full title and address are in the name even when the row cuts them on screen. The address in a name follows D3 to D6.

**A5. The Enter line is a status.** It is announced without taking focus:[13] when typing has paused for about half a second, the screen reader says the Enter line and the number of rows: "Enter: search with Example Search for rust bo. 3 suggestions." or "Enter: go to example.org. No suggestions." It is said again only when it changes in kind (from going to searching, or the other way) or the number of rows changes. The half second is a guess; too little and it talks over typing, too much and it is late.

**A6. Messages that stop the person** (S3, S5, "This address is too long to show in full") are shown in a line under the field, tied to the field as its error text, and announced at once.

**A7. "Removed from history: Rust book reviews."** is announced when [section 4.3](#43-removing-a-suggestion) removes a row.

**A8. Nothing is said by colour, shape or position alone.**[13] The site name (A2), the kind of a row (G9), "Not secure" (D4), the state of the switch (6.2) and the highlighted row are each also words or a state. The highlighted row differs from the others by more than its colour, for example a bar at its start, with a contrast of at least 3 to 1.[13]

**A9. The panel and the field work in the system's high-contrast themes, at 200% text size and at 100%, 150% and 200% scaling.** Text in a row may be cut; it never overlaps.

**A10. The panel opens and closes without animation.**

None of this has been heard through a screen reader. The order of a row's name (A4), and how much is announced and when (A5), should be tried with people who use one, in #72's trial or #81's test.

## 9. Tests

### 9.1 T1: typing with default settings causes no network request

**What it shows.** That while a person types in the address field, with the settings as they are on first start, the program opens no network connection of any kind: no request, no name lookup, no connection made in advance. It watches the program from outside, so it also catches what the browser's engine or a library might do by itself, which a test inside the program cannot see.

**Where it runs.** In the Linux check, in a virtual display, under `strace`, which records the program's calls to the operating system.

**Steps.**

1. Make an empty profile folder. The test asserts that it holds no settings file: these are the default settings.
2. Start the window under `strace`, following every process and thread it starts, recording the calls `connect`, `sendto`, `sendmsg` and `sendmmsg`:

   ```sh
   xvfb-run -a strace -f -qq -e trace=connect,sendto,sendmsg,sendmmsg -o net.log \
       <the window> --profile <empty folder> --check-typing
   ```

   `--check-typing` stands for a step of the window's self-check; the names are the developers' to choose. The self-check of pull request #64 (`--check`) is the model.
3. The script loads three pages from files in the repository, which refer to nothing on the network, bookmarks one, and opens one in a second tab. The history, the bookmarks and the tabs now have something to suggest.
4. The script types each text below into the field **one character at a time, through the same path as a real key press**, not by calling the function that builds the list. After each text it waits for the panel to settle, moves the highlight down through every row and back, and presses Escape twice. It never presses Enter.

   | Text typed | What it would tempt a careless program to do |
   | --- | --- |
   | `rust programming` | ask a search engine for suggestions |
   | a word from the title of a loaded page | fetch an icon for a row; connect in advance to the first row |
   | `example.org` | look the name up; connect in advance |
   | `https://example.org/a?b=c` | the same |
   | `tripwire.invalid/` | the same |
   | `192.0.2.1` | connect in advance to a numeric address |
   | `intranet` | look the word up to see whether it is a machine nearby |
   | `ana@example.org` | |
   | a pasted text of 300 characters | |

   The script asserts that a row appeared for the second text. Otherwise a test in which no list was ever built would pass.
5. The script waits five seconds, so that anything delayed has time to happen, and closes the window.

**Pass.** The script's own assertions held, and `net.log` has:

- no line with `sa_family=AF_INET` or `sa_family=AF_INET6`, to any address, the computer's own included; and
- no connection to a local socket whose path contains `systemd/resolve` or `avahi-daemon`, the two services that look names up for a program; and
- no local socket path that is not on a short list kept beside the test (the display server; the session bus, if the window uses it). A new path fails the test until someone adds it with a reason. This is the guard against the program asking another program to use the network for it.

**The control.** The same job runs the harness once more with a script that does press Enter, on an address served by the test itself on `127.0.0.1`. That log must contain an `AF_INET` connection. If it does not, the harness is blind, and the job fails. A test that cannot fail proves nothing.

**What was tried.** The method, not yet the test: on 10 December 2026, on Debian 13 with strace 6.13, the same `strace` line was run on four small commands.

| Program | Lines with `AF_INET` or `AF_INET6` |
| --- | --- |
| `ls /` | 0 (the log was empty) |
| `getent hosts example.org` (a name lookup, nothing else) | 1: `connect(3, {sa_family=AF_INET, sin_port=htons(53), …})` |
| `curl http://example.org/` | 8, the lookup and the connections |
| `curl http://127.0.0.1:9/` (nothing is listening) | 1: a connection that fails is recorded too |

So the rule tells a quiet program from one that only looks a name up. In the trial the name lookup also tried a local socket, `/var/run/nscd/socket`, before it used the network; paths like that are why the third part of the rule exists. The method has not been run on the browser's window, which is not on `dev` yet, nor on the build service's machines; whether `strace` may be used there is an assumption to check first.

**What can run now.** The minimal window of #55 has no list, tabs or bookmarks, but the rule that its interface sends nothing is the same rule ([section 8, item 13, of the UX direction](../ux-direction.md#8-what-the-minimal-window-of-55-should-already-respect)). Steps 1, 2, 4 and 5 can run on it as soon as it is on `dev`, with the control; step 3 and the assertion about a row follow when there is a list.

**What it cannot see.** A request made through a kernel interface that does not use these calls (`io_uring`). As a guard, the job also prints every `socket` call that makes an `AF_INET` or `AF_INET6` socket, as a warning for a person to read. And it does not run on Windows, the first platform: see T2 and [follow-up 3](#12-proposed-follow-ups).

### 9.2 T2: the same, counted inside the program

On Linux and Windows, in `cargo test`. Every request that the interface itself makes goes through one function, which counts requests and records what each was for. A test feeds the texts of T1 to the address field's model, one character at a time, with default settings, and asserts that the count is zero. The same test with `search.suggestions` on must count more than zero, which shows that the counter counts.

### 9.3 T3: nothing goes round the counter

A check in the style of `etc/ci/check_engine_calls.py`: no file of the window's code, other than the one that holds the counting function, names a network interface (`std::net`, or a crate that opens connections). T2 means something only while T3 holds.

### 9.4 T4: what is sent when the switch is on

With `search.suggestions` on and an engine whose addresses point at a recorder that the test runs on `127.0.0.1`:

| Do | The recorder must see |
| --- | --- |
| Type `rus`, slowly | Only GET requests to the suggestion address, with `r`, `ru` or `rus` in the place for the text and nothing else in the address (W1) |
| Look at the headers of those requests | No `Cookie`, `Referer`, `Origin` or `Accept-Language` (W4), also after an answer that tries to set a cookie (W5) |
| Type `example.org` letter by letter | Requests for `e` up to `example` at most; none whose text has a dot in it (W6) |
| Type `ana@example.org`, `/home/ana/x`, `https://example.org/a`, and a text of 101 characters | No request whose text has an `@`, a slash or a colon in it, and none for the long text (W6) |
| Paste `rust`; then type a space and `b` | Nothing after the paste; one request after the typing (W7) |
| Type `rus` in a private window | Nothing (W8) |
| Answer with ten suggestions, one of them 500 characters long, one with a control character | Three rows at most, each 100 characters at most, no control character (W10) |
| Turn the switch off and type `rus` | Nothing |
| Change the engine | The switch is off (6.2) |

### 9.5 T5: the tables of this document as unit tests

Every row of the tables in [section 3.4](#34-worked-examples) is a test of the function that makes the resting form, the strong part and the cut form from an address; every row of [section 5.2](#52-worked-examples) is a test of the function that reads typed text. The tables are the test data. A row that the real parser and the real Unicode data decide differently from the model is a finding: either the rule or the table is corrected in this document, in the same pull request as the code.

### 9.6 T6: keyboard and names

- In the window's self-check: Ctrl+L, type a text, Down, Down, Escape, Escape. The field must again hold the page's address, selected, and the page must have received no key.
- Tab from the field reaches the next control in one press; F6 reaches the page.
- Once #72 has settled how names and roles are exposed: a test that the field, the list and each row have the role and name of A1, A3 and A4, and that the description of A2 holds the site name.
- The colours of D7 and A8 are in the palette that #82 checks for contrast.

### 9.7 T7: the default engine

This test is new (changed by decision 2 of the UX direction). With an empty profile folder, the settings read back as `search.engine` = Brave Search (changed on 1 January 2027, issue #2711) and `search.suggestions` = off. The entry for Brave Search has one address, `https:`, as section 5.3 gives it, and it does not carry a code that names this browser, a partner or an installation. A search for `rust programming` loads the search address with `rust programming` in `q` and nothing else added (section 5.5). T1 already shows that, with these settings, typing sends nothing.

## 10. Settings this specification needs

| Setting | Values | Default | Where a person changes it |
| --- | --- | --- | --- |
| `search.engine` | an engine from the list; never empty (changed by decision 2 of the UX direction) | Brave Search (changed on 1 January 2027, issue #2711) | Settings, Search (changed by decision 2 of the UX direction) |
| `search.suggestions` | off, on | off, until the person turns it on (changed by decision 2 of the UX direction) | Settings, Search (changed by decision 2 of the UX direction) |

The welcome page and the panel under the field, which this table used to name as places to change these settings, are gone from it (changed by decision 2 of the UX direction).

There is no setting for the number of rows, their order, or for hiding a kind of row. Each would be a thing to test and to explain; they can be added when someone needs them.

## 11. For the owner

**Decision 2, the search engine, is answered: Brave Search is the default** (changed on 1 January 2027, issue #2711). From 10 December 2026 until then the answer was Qwant, and the table below records what that answer changed. This section used to say that the decision was open and what each of its options (a), (b) and (c) would mean for the field. That text is withdrawn. The owner's answer is closest to option (a), one engine from the first start, with two differences: the engine is named, and a paid search arrangement with it is not ruled out. This document needs nothing from such an arrangement, and nothing in the field is sponsored (G1).

What the answer changed in this document, so that a statement that was taken out can still be found:

| Before | Now |
| --- | --- |
| The default engine was open (status line, "In brief") | Qwant (status line, "In brief", section 5.3) |
| `search.engine` could be empty, "none chosen yet" | It is never empty; Qwant is set at first start (5.3, 5.4, 10) |
| The Enter line "Enter: choose a search engine to search for …", and a panel of engines under the field | Withdrawn. The Enter line always names an engine (4.2); the engine is changed in Settings only (5.4) |
| The choice of engine, and the switch for suggestions, on the welcome page (#78) | Neither. The welcome page has no choice of engine (section 5.13 of the UX direction); the switch is in Settings, under Search (6.1) |
| The switch could not be turned on with no engine: "Choose a search engine first." | Withdrawn with the state it belonged to (6.2) |
| The switch's wording named "Example Search" | It names Qwant (6.2) |
| Nothing said about what a particular engine's suggestion service receives | Section 6.4, with sources, and what is not known |
| No test of the default | T7 (9.7) |

In every case, suggestions from the engine are off until the person turns them on (changed by decision 2 of the UX direction).

There is nothing the owner must decide for this to be built. Two questions are the owner's, because they touch what the project says to people and to a company, and neither blocks anything, since suggestions are off by default and search works without them (both are in 6.4):

1. Whether the browser may call Qwant's suggestion address, and on what terms. Qwant publishes no documentation of it that was found, and the one request tried was refused. A search arrangement with Qwant, which the owner has not ruled out, is where this could be settled; nobody has been in touch with Qwant.
2. Whether the "What is sent" text of the switch should link to Qwant's own privacy policy.

The words shown to people (sections 4.2 and 6.2) remain proposals in plain language, and the tone of voice remains the owner's.

## 12. Proposed follow-ups

None has been filed.

1. **The look-alike check for host names.** Build D6 from the Unicode data, with rows 25 to 35 of section 3.4 as its tests; decide how the data is kept up to date. Consider a list of country endings for test f, as Chrome has, to spare honest names.
2. **The browser's engine and the address field.** Confirm, and fix where needed: that a web page cannot send the tab to a `data:` address, as Firefox and Chrome prevent;[16][2] what happens to a user name and password in an address that a page, not the person, navigates to (D3 covers the display, S4 only what is typed); that a web page cannot open or frame an `about:` page of ours; and that the engine makes no connection in advance by itself (T1 will show it).
3. **T1 on Windows.** Windows is the first platform and T1 runs on Linux. Find the equivalent of watching a program's connections on a Windows build machine, or say why T2 and T3 are enough there.
4. **For #75, the site button:** the states for `http:`, `file:`, `about:`, `data:` and `blob:` pages (D11); the host wrapped over several lines in the panel, since the field shows one; the `xn--` form beside the name when they differ, and a plain sentence when D6 has coded a label.
5. **For #73, commands and keys:** the rows of section 7.1; and Ctrl+K, Ctrl+E, Shift+Enter and Ctrl+Enter.
6. **For #79:** the switch and its wording (6.2) in Settings, under Search, beside the engine; the list of engines and how the person changes the engine (5.4). **For #78:** nothing from this document: the welcome page has no choice of engine and no switch (changed by decision 2 of the UX direction).
7. **For #77:** the wording of "This browser cannot open … addresses" (S5), and the page that offers `http://` when `https://` does not answer.
8. **For #81, the usability test:** the fixed order of G6 against one ranked list; whether people miss completion inside the field and a list on focus (section 4.5); A4 and A5 with people who use a screen reader; D10 with people who read a right-to-left script.
9. **The minimal window's address reader** (pull request #64): bring it to S1 to S9 when search is built; until then its message for text that is not an address stands.
10. **The list of engines:** the list is in [search-engines.md](search-engines.md), with Brave Search as the default (decision 2 of the UX direction, changed on 1 January 2027); open is the form of each engine's suggestion answer.
11. **Delete the model** in `docs/design/ux/address-field/model/` when the unit tests of section 9.5 exist.
12. **Qwant's suggestion service** (changed by decision 2 of the UX direction): find out, through whoever speaks for the project, and not before, whether the browser may call `https://api.qwant.com/api/suggest/`, on what terms, with what request, and in what form the answer comes, so that W10 can be tried against it (section 6.4). Until then the switch can be built and tested against a recorder (T4).

## 13. Assumptions and limits

- **Nothing here has been built, and nobody has used it.** The tables of sections 3.4 and 5.2 come from a model in another language than the browser's, with another parser that follows the same standard. Section 9.5 exists to catch the differences.
- **Judgements, not findings:** seven rows (G5); the limits of two, two and three, and the fixed order (G6); 90 days (G7); 150 milliseconds (W2); three suggestions of 100 characters (W10); half a second (A5); 24 characters as the least width, and 600 pixels as the least width of the window (D12); 32,768 characters (D13).
- **The look-alike check is a subset** of what Chrome and Firefox do, and section 3.5 says what it misses.
- **No reader of a right-to-left script, and no user of a screen reader or an input method, has been asked.**
- **T1's method was tried on small programs only,** on one Linux machine. Whether it can run on the build service, and what the window does at start-up, are not known.
- **Qwant's suggestion service was not seen working** (changed by decision 2 of the UX direction). The one request tried was refused (section 6.4), so the form of its answer, and whether the browser may call it, are not known. What Qwant does with the typed text is taken from its general privacy statements, and the reading that they cover the suggestion service is ours, marked as such.
- **What other browsers do** is taken from their makers' pages, read on 10 December 2026, and from the record of what was seen that day ([observations.md](observations.md)). A statement about another browser is a statement about that day.

## Sources

Each page was fetched on 10 December 2026. Under each is the wording this document relies on, copied from the page and compared with the page's text by a program before it was accepted. That check shows the words were on the page; whether they support what is said here is the author's reading. Source [21] is a list of names, and the lines under it are entries of that list. Where a page is a table, `|` stands between its cells.

<!-- sources: generated from the ledger -->

- [1] https://url.spec.whatwg.org — WHATWG: URL Standard, section 4.8, URL rendering
  - "Browsers should not render a URL’s username and password, as they can be mistaken for a URL’s host"
  - "Browsers should ensure that at least the registrable domain can be shown"
  - "When the full host cannot be rendered, browsers should elide"
  - "Otherwise, the scheme may be replaced or supplemented with a"
  - "Browsers may choose to not decode certain sequences"
  - "Browsers should render bidirectional text as if it were in a left-to-right embedding."
  - "so in this case it is particularly advisable to only render a URL’s"
- [2] https://chromium.googlesource.com/chromium/src/+/HEAD/docs/security/url_display_guidelines/url_display_guidelines.md — Chromium docs: Guidelines for URL Display
  - "When the full hostname cannot be displayed, elide labels starting from the front."
  - "Ideally, consider highlighting only the registrable domain component"
  - "In Chrome, we often remove subdomains “www” and “m” as a special case to simplify the origin"
  - "On most platforms, Chrome’s omnibox limits URL display to 32kB"
  - "Space and other invisible characters should be displayed in encoded form."
  - "so Chrome no longer allows websites to navigate directly to Data URIs in the top frame"
  - "filesystem URIs and blob URIs embed the origin from which they originated as the first component after the URL scheme."
  - "If a font is missing a glyph for a character, it may render as a blank"
  - "IPv4 literals should be converted to canonical form for display."
  - "URL spoofing vulnerabilities also include “dynamic” spoofing attacks that rely upon the browser failing to update a URL display"
  - "(Note that Chrome's omnibox does not currently do this style of highlighting.)"
- [3] https://chromium.googlesource.com/chromium/src/+/main/docs/idn.md — Chromium docs: Internationalized Domain Names (IDN) in Google Chrome
  - "Google Chrome decides if it should show Unicode or punycode for each domain label (component) of a hostname separately."
  - "Latin, Cyrillic or Greek characters cannot be mixed with each other"
  - "If two or more numbering systems (e.g. European digits + Bengali digits) are mixed, show punycode."
  - "is identical to one of the top domains after removing diacritic marks"
  - "the TLD is not one of the TLDs known to host a large number of Cyrillic domains"
- [4] https://wiki.mozilla.org/IDN_Display_Algorithm — Mozilla wiki: IDN Display Algorithm
  - "This system permits whole-script confusables"
  - "Display as Punycode labels which have sequences of the same nonspacing mark"
- [5] https://www.unicode.org/reports/tr39 — Unicode Technical Standard 39: Unicode Security Mechanisms
  - "The string qualifies as Single Script, or"
  - "Latin + Han + Hiragana + Katakana; or equivalently: Latn + Jpan"
  - "define internalSkeleton(X) to be the following transformation on the string"
- [6] https://publicsuffix.org — Public Suffix List
  - "Highlight the most important part of a domain name in the user interface"
- [7] https://support.mozilla.org/en-US/kb/address-bar-autocomplete-firefox — Mozilla Support: Address bar autocomplete suggestions in Firefox
  - "icon will indicate that a matching result is a bookmark; the text _Switch to Tab_ will indicate an open tab."
  - "pages (bookmarks, history, open tabs) where every search term is part of the title, part of a tag or part of the web address (URL)"
- [8] https://support.mozilla.org/en-US/kb/search-suggestions-firefox — Mozilla Support: Search suggestions in Firefox
  - "When search suggestions are enabled, the text you type is sent to your default search engine."
  - "To show search suggestions in Private Browsing windows, put a check mark next to"
- [9] https://firefox-source-docs.mozilla.org/browser/urlbar/nontechnical-overview.html — Firefox Source Docs: Address bar, Nontechnical Overview
  - "The view shows a maximum of 10 results by default."
  - "its purpose is to show the user what will happen when they press the enter key without first selecting a (non-heuristic) result"
  - "Valid URLs are based on the Public Suffix List."
  - "sorted by a metric called frecency, a combination of how frequently and how recently a page is visited"
  - "By default, the search suggestions group is shown before the general results group"
- [10] https://support.google.com/chrome/answer/13730681?hl=en — Google Chrome Help: How Chrome keeps your URL & search data private
  - "To provide suggestions and search results more quickly, Chrome may preconnect to your default search engine in the background."
  - "As you type, the text is sent, along with your IP address and search information stored on your computer as "cookies," in order to provide suggestions to autocomplete your search queries."
  - "If you enter certain types of sensitive information in the address bar like passwords, local filenames, or HTTPS URLs with paths, Chrome detects it."
- [11] https://mullvad.net/en/browser/hard-facts — Mullvad: The Mullvad Browser hard facts
  - "No search suggestions when you start typing. Enabling this leaks what you type to the search"
- [12] https://www.w3.org/WAI/ARIA/apg/patterns/combobox — W3C WAI-ARIA Authoring Practices Guide: Combobox Pattern
  - "The character string the user has typed will become the value of the combobox unless the user selects a value in the popup."
  - "DOM focus remains on the combobox and the combobox has"
- [13] https://www.w3.org/TR/WCAG22 — W3C: Web Content Accessibility Guidelines (WCAG) 2.2
  - "status messages can be programmatically determined through role or properties such that they can be presented to the user by assistive technologies without receiving focus."
  - "Color is not used as the only visual means of conveying information"
  - "When a user interface component receives keyboard focus, the component is not entirely hidden due to author-created content."
  - "The size of the target for pointer inputs is at least 24 by 24 CSS pixels"
  - "Any keyboard operable user interface has a mode of operation where the keyboard focus indicator is visible."
  - "then focus can be moved away from that component using only a keyboard interface"
  - "The visual presentation of text and images of text has a contrast ratio of at least 4.5:1"
  - "The visual presentation of the following have a contrast ratio of at least 3:1 against adjacent color(s):"
- [14] https://support.mozilla.org/en-US/kb/keyboard-shortcuts-perform-firefox-tasks-quickly — Mozilla Support: Keyboard shortcuts - Perform common Firefox tasks quickly
  - "Open Address or Search in New Foreground Tab"
  - "Delete Selected Autocomplete Entry \| Shift + Del"
  - "Focus Address Bar \| F6 Alt + D Ctrl + L"
  - "Web Search with Default Search Engine \| Type ? and a space (or only ?) into empty Address Bar"
  - "for Web Search with Default Search Engine"
- [15] https://support.google.com/chrome/answer/157179?hl=en&co=GENIE.Platform%3DDesktop — Google Chrome Help: Chrome keyboard shortcuts (Computer)
  - "Ctrl + l or Alt + d or F6"
  - "Down arrow to highlight + Shift + Delete"
  - "Type a search term + Alt + Enter"
  - "Ctrl + k or Ctrl + e"
- [16] https://blog.mozilla.org/security/2017/11/27/blocking-top-level-navigations-data-urls-firefox-59 — Mozilla Security Blog: Blocking Top-Level Navigations to data URLs for Firefox 59 (27 November 2017)
  - "Firefox 59 will prevent web pages from navigating the top-level window to a data URL"
- [17] https://support.mozilla.org/en-US/kb/how-stop-firefox-making-automatic-connections — Mozilla Support: How to stop Firefox from making automatic connections
  - "Firefox will open predictive connections to sites when the user hovers their mouse over thumbnails on the New Tab page or the user starts to search in the Search Bar"
- [18] https://www.rfc-editor.org/rfc/rfc6761.txt — RFC 6761: Special-Use Domain Names
  - "The domain "test.", and any names falling within ".test.", are"
  - "Domain Name Reservation Considerations for Example Domains"
- [19] https://w3c.github.io/FileAPI — W3C: File API, section 8.3.1, Origin of blob URLs
  - "The origin of a blob URL is always the same as that of the environment that created the URL"
- [20] https://support.apple.com/guide/safari/advanced-ibrw1075/mac — Apple Support: Change Advanced settings in Safari on Mac
  - "Have the Smart Search field show the full address of the website you’re viewing instead of just the domain name."
- [21] https://docs.rs/accesskit/latest/accesskit/enum.Role.html — docs.rs: accesskit 0.25.2, enum Role
  - "EditableComboBox = 57,"
  - "ListBoxOption = 10,"
  - "ListBox = 87,"
  - "Status = 116,"
- [22] https://support.google.com/chrome/answer/95617?hl=en — Google Chrome Help: Check if a site's connection is secure
  - "Not secure: Proceed with caution. Site connection isn't private."
- [23] https://github.com/mozilla-firefox/firefox/blob/main/services/settings/dumps/main/search-config-v2.json — Firefox source: search-config-v2.json, the entry for Qwant
  - "https://api.qwant.com/api/suggest/"
  - "https://www.qwant.com/"
  - "partnerCode": "brz-moz"
- [24] https://help.qwant.com/hc/en-us/articles/51727570783761-Privacy-policy — Qwant Help Center: Privacy policy
  - "remains at all times your search engine that preserves your privacy, without targeted advertising or retention of your search history"
  - "we retain for three days the called URL and the request"
  - "The search keywords"
  - "The first three bytes of your IP address"
- [25] https://help.qwant.com/hc/en-us/articles/48080396480273-What-data-does-Qwant-collect-when-I-perform-a-search — Qwant Help Center: What data does Qwant collect when I perform a search?
  - "Your search: the words you typed"
  - "Your IP address"
  - "may receive some technical data (your IP address, your query)"
- [26] https://forum.vivaldi.net/topic/26200/qwant-and-other-search-engines-suggestions-feature — Vivaldi Forum: Qwant and other search engines "suggestions" feature (a user's post, not Qwant's)
  - "seems to be proprietary, and subject to payed licenses"

About sources [23] to [26], fetched on 10 December 2026 like the others: the quotes of [23] and [26] were compared with the downloaded files by a program (`grep`). The two Qwant pages [24] and [25] refuse plain downloads (HTTP 403, and a check for bots that was not got around), so their text was taken from the copy that the search tool's page-extraction returned, and their quotes were compared with it by eye, not by a program. [26] is the remark of a forum user, kept only because it is the one thing found about the terms of Qwant's suggestion address; it is not evidence of them.

<!-- sources: end -->
