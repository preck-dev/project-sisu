<!-- Copyright (c) Preck.Dev

     This Source Code Form is subject to the terms of the Mozilla Public
     License, v. 2.0. If a copy of the MPL was not distributed with this
     file, You can obtain one at https://mozilla.org/MPL/2.0/. -->

# Specification: settings: structure, search and wording

- **Status:** the specification since its pull request (#232) was merged on 11 December 2026; changed twice since (see the two lines "Changed" below)
- **Built:** the page, its seven categories, its search, "Put back" and "Changed by you", and the file `fixed-settings.json`, for the things that the browser does today, in issue [#285](https://github.com/Preckster/project-sisu/issues/285). [`docs/shell.md`](../../shell.md#settings-issue-285) says which they are, and what each does
- **Date:** 11 December 2026
- **Changed:** 11 December 2026, with the specification of own requests (issue [#233](https://github.com/Preckster/project-sisu/issues/233)): the two checks are off in a new profile until a qualified lawyer's written answer exists. What changed is listed under [Changed with own requests](#changed-with-own-requests), and each place is marked "(changed with own requests, #233)" where it stands
- **Changed:** 11 December 2026, with [the specification of the blocker's lists](../blocker-lists.md) (follow-up 7 of its section 14, issue #222): rule EP7, and the row of the string `lists_failed` in section 12, each marked "(changed with the blocker's lists, #222)"
- **Changed:** 22 December 2026, with [the design of proxy settings](../proxy.md) (issue #539): the group "Network" under General, marked "(changed with the proxy, #539)" where it stands. The model that printed the tables was not run again, so what is said of its counts and drawings is of the page without this group
- **Changed:** 30 December 2026, with issue #2390: `cookies.third_party` is refused or allowed, the same in both modes, and has a list of exceptions, `cookies.third_party_sites`, both in the group "Embedded sites". So a mode gives values to two settings of the page, not three. The model's tables and drawings elsewhere in this document were not run again
- **Changed:** 31 December 2026, with issue [#2511](https://github.com/preck-dev/project-sisu/issues/2511): the list `windows.popup_sites`, "Sites that may open new tabs", in the group "New tabs" of Privacy and protection ([rule NT7 of new tabs](new-tabs.md#when-a-tab-may-be-opened)). The counts of things and lists in this document are those of before it.
- **Changed:** 1 January 2027, with issue #2584: the switch `pages.separate_processes` in the group "Pages" of General, shown on Windows. The counts of things in this document are those of before it
- **Changed:** 24 December 2026, with issue #852: the setting `accessibility.motion_pages`, "Ask websites for less motion", marked "(changed with #852)" where it stands. It decides part of EY1: a page can be told of less motion, only when the person turns this on. The model was not run again
- **Issue:** [#79](https://github.com/Preckster/project-sisu/issues/79)
- **Builds on:** [the UX direction](../ux-direction.md), section 5.9 and the owner's decisions 1 to 4 and 7 of its section 7; [the specification of the first-run screen](../first-run.md), sections 7, 8 and 15; [the specification of the requests the browser makes on its own](../own-requests.md), sections 9, 10 and 14; and the specifications of [the address field](address-field.md), [the site button](site-button.md) and [permission prompts](permission-prompts.md), each in its section "Settings this specification needs"
- **Touches:** #73 (commands and keys), #77 (the broken-site flow), #78 (the new tab page and the welcome page), #81 (the usability test), #82 (palette and sizes), #172 (the privacy notice and the terms), #177 (crash reports), #178 (the archive of the legal texts), #179 (licences and notices), #221 (the updater), and the installer and the row of tabs, which have no issue yet

Five specifications have each ended with a table of the settings they need, and each has said that the names, the page and its words belong to this one. This document gathers them. It says what the settings page looks like, which settings are on it and in what order, what each says in one sentence, what its usual value is in each of the two protection modes, and what leaves the computer because of it. It says how the search finds a setting, how everything is put back and what that does not touch, how one file fixes two switches for every account on a computer, and where a person is asked whose profile is older than the checks for updates. Each rule has a short name (EL2, EF3, ER5 and so on) so that code, tests and review comments can point at it. The names begin with E so that they cannot be confused with the rules of the other specifications.

**A setting is here only because a specification asks for it.** Every row of the tables in [section 5](#5-the-seven-categories) names the document that asks. What nobody asks for is left out, and [section 5.8](#58-left-out-on-purpose) lists what a reader might look for.

**It contains no legal text.** The page shows the terms of use and the privacy notice, and says which version a person accepted. The texts themselves, and the lines that say what changed in a version, are for a lawyer and the owner to write, as [the first-run screen's specification](../first-run.md#52-the-rules) says.

It is a specification for a browser that has no settings, no profile, no blocker and no updater yet. Nothing in it has been tried with people. Where a number, an order or a wording is a judgement and not a finding, the text says so where it stands or [section 18](#18-assumptions-and-limits) does: that section lists every one.

## In brief

| Question | Answer |
| --- | --- |
| What is it? | A tab, `about:settings`, with a search field at the top, a list of seven categories, and one category shown at a time ([section 3](#3-the-page)). Opening it, or any part of it, sends nothing. |
| Which categories? | The seven of the UX direction, in its order: General, Privacy and protection, Search, Appearance, Keyboard, Accessibility, About. There is no account category, nothing asks for anything, and nothing mentions donations ([EL5](#32-the-rules)). |
| How many settings? | Thirty-four settings and five lists, with ten lines, buttons and pages beside them: forty-nine things in all (changed with the proxy, #539, the palette, #550, #852, #1126, and scrolling with the middle button, #1227). Which of them a build shows depends on what it can do ([EE10](#41-the-rules)). Two more have a place and are in no build yet ([section 3.3](#33-the-tree)). |
| What does a setting say? | Its name, one sentence about what it does, and its state in words. If the browser sends something because of it, the sentence says what and to whom, in both states ([section 4](#4-every-setting)). |
| What is the usual value in each mode? | The same in both, except for the three settings that the mode itself sets. The tables of [section 5](#5-the-seven-categories) give both columns for every setting. |
| What leaves the computer? | Twenty-two of the forty-nine things (changed with the proxy, #539, the palette, #550, and #852) can make the browser send something, or change what a site gets or can find out; [section 4.3](#43-what-can-leave) lists them. One button on the page shows only those. |
| How does the search work? | As the person types, on the computer. Every word typed has to begin a word of the setting: of its name, its sentence, its values, its category, or of a short list of other words such as "third party" and "IP". Any word of a name or a description therefore finds its setting ([section 6](#6-search)). |
| What if there is no such setting? | The page says so, and for eight subjects it says why: there is no language setting, no telemetry, no account, and so on ([EF7](#61-the-rules)). |
| How is everything put back? | One button at the end of General. It asks first, lists every setting that will change, and says what it does not touch: the protection mode, history, bookmarks, downloads, passwords, cookies and site data, the three lists and your proxy settings (changed with the proxy, #539). "Undo" gives everything back ([section 7](#7-putting-everything-back)). |
| What about the two switches for the browser's own requests? | They stand where their specification puts them, with its words. A file beside the program can fix them to off for every account on a computer, and to on only where the check is on by default ([section 8](#8-one-file-for-every-account); changed with own requests, #233: it used to fix them either way). A person whose profile is older than the checks is shown both switches once, both off ([section 9](#9-a-profile-that-is-older-than-the-checks)). In a new profile both are off as well, until a qualified lawyer's written answer exists, and the welcome page asks about them (changed with own requests, #233: a new sentence; [EE4](#41-the-rules)). |
| Does it work from the keyboard? | Yes, all of it. Nothing is chosen by moving through it ([section 10](#10-keyboard-pointer-and-focus)). |
| What is for the owner? | Nine notes in [section 16](#16-for-the-owner-and-for-the-lawyer), each with the decision this document takes, and five questions for the lawyer. None blocks building the page. |

## Changed with own requests

The specification of own requests was changed after a legal review of the questions it puts to a lawyer (issue [#233](https://github.com/Preckster/project-sisu/issues/233)): a check is on in a new profile only where the release has it on by default, and until a qualified lawyer has answered that specification's question 1 in writing, no release has ([rule UO2 of own requests](../own-requests.md#91-the-rules)). This document was merged with both checks on in every new profile. The table says what it now says, and where. Each place is marked "(changed with own requests, #233)". None of it is legal text.

| # | What | What this document now says | Where |
| --- | --- | --- | --- |
| 1 | The usual value of the two checks | It is the default of the release that made the profile: off for both today, in both modes. The tables and the drawings show a profile made today | [EE4](#41-the-rules), the tables of sections 5.2, 5.7 and 11.2, the drawings of sections 5.2, 5.7 and 6.6 |
| 2 | "Put all settings back" | A check that is off by default is left as its person set it: putting back neither turns it on nor turns off one that the person turned on. The question says so | [ER3](#71-the-rules), [EU6](#91-the-rules), sections 7.2 to 7.4 |
| 3 | The file beside the program | It can turn a check off anywhere. It can turn a check on only where the release that made the profile has that check on by default | [EA9](#81-the-rules), [section 8.2](#82-the-file-worked), question 1 of [section 16](#16-for-the-owner-and-for-the-lawyer) |
| 4 | A new profile, and one that is older than the checks | A new profile is asked about its checks on the welcome page, by that specification's rule UO7. The view of section 9 stays what it was: the asking of a profile that has no welcome page to come | [Section 9](#9-a-profile-that-is-older-than-the-checks) |
| 5 | The date on which a person turned a check on | The profile keeps it, as that specification's rule UO7 has it. Settings does not show it | [EN4](#111-the-rules) |

That specification's follow-up 20 asked this document three things: the usual value of the two switches, what putting everything back does to them, and whether Settings shows the date. Rows 1, 2 and 5 answer them.

Other places said what these rules used to say, and were changed with them: a row of "In brief", two rows of the table of section 1, the row "Usual value" of section 2, EP6, EP7, EB2, the paragraph under ER5, the opening of section 8, EA3, EA4, ET10 and the count of faults in section 14, note 5 and question 1 of section 16, and section 18. Each is marked where it stands. The tables and drawings that the model prints carry no mark in their rows. Those that changed with these rules are the tables of sections 5.2, 5.7, 7.3, 7.4, 8.2, 9.2, 11.2 and 12.1, the drawings of sections 5.2, 5.7, 6.6 and 7.2, and row 15 of section 10.3.

## 1. What issue #79 asks for, and where it is

| Issue #79 and its ticket ask for | Where |
| --- | --- |
| The seven categories of section 5.9 of the UX direction | [EL3](#32-the-rules) and [section 5](#5-the-seven-categories); the model fails if the names or their order differ from that section |
| Every setting has a one-sentence description | The column "Its sentence" of the tables of section 5, and [EE2](#41-the-rules). Four things show words that another specification fixed and that run to more than one sentence; EE2 names them |
| A default, in each protection mode | The two columns "Usual value" of the same tables, and [EE4](#41-the-rules). This document says "usual value" where the issue says "default" ([section 2](#2-words-used-here)) |
| Where it applies, a statement of what leaves the computer | The column "What leaves the computer" of the same tables, [EE3](#41-the-rules) and [section 4.3](#43-what-can-leave) |
| Search finds a setting by any word of its name or description | [EF3](#61-the-rules). The model tries every such word, one by one |
| A way to put everything back, which says what it does not touch | [Section 7](#7-putting-everything-back): rules ER1 to ER9, the question in 7.2, and the table of 7.4 |
| Settings that exist only because another specification asks for them are named with their source | The column "Asked for by" of the tables of section 5 ([EL4](#32-the-rules)) |
| Settings nobody asks for are left out | [Section 5.8](#58-left-out-on-purpose) |
| A model that prints the tree and the search results | The model was a throw-away program; its tables are now the unit tests of `preck/shell/src/settings/` (rule [ET1](#14-tests)), and the model was deleted with issue #285 |
| Plain British English, no product name, English only | [EX2 to EX4](#12-every-word); the model checks every string for a name, for donations and for praise. The spelling was read, not checked by a program |

The owner's decisions that the issue records:

| Decision | Here |
| --- | --- |
| About has no "how to help" and no donation line (decision 4) | [EL5](#32-the-rules) and [EB7](#57-about). No string mentions donations, and a search for "donate" finds nothing and says nothing more ([section 6.3](#63-searches-worked)) |
| Search shows Brave Search as the default engine (decision 2, changed on 1 January 2027, issue #2711) | [Section 5.3](#53-search) |
| Privacy and protection lets the person switch between User-friendly and Privacy first (decision 3) | [EP1 to EP4](#52-privacy-and-protection) |
| Settings are in English only for the first release (decision 7) | [EX2](#12-every-word); there is no language setting, and the search says so ([EF7](#61-the-rules)) |

The follow-up from the specification of own requests, point by point:

| It asks for | Answer | Where |
| --- | --- | --- |
| The two switches with their notes, and the lines of its section 10.3 | Both stand where it puts them, with its fourteen strings unchanged; the model takes them from its model | [EP6](#52-privacy-and-protection), [EB1 and EB2](#57-about), [section 12.2](#122-words-taken-from-the-other-specifications) |
| "Check now" | Under About, beside the version. Opening About does not press it | [EB1](#57-about), [EL6](#32-the-rules) |
| The line after 14 days without a check (its rule UV4) | Under the version, in its words, while a switch is on. This document adds a like line under the date of the lists | [EB1](#57-about), [EP7](#52-privacy-and-protection) |
| A way for an administrator to set both switches for every account on a computer | One file beside the program, which fixes them: "set" is read as "fix". It fixes a check to off anywhere, and to on only where the check is on by default (EA9; changed with own requests, #233) | [Section 8](#8-one-file-for-every-account) |
| Where a person whose profile predates the checks is asked (its rule UN3) | In Settings itself, opened once in a tab with the two switches and nothing else, both off | [Section 9](#9-a-profile-that-is-older-than-the-checks) |

What the other specifications handed to this one, in their lists of follow-ups:

| From | It asks for | Where |
| --- | --- | --- |
| [The first-run screen](../first-run.md#17-proposed-follow-ups), follow-up 1 | The control that switches the mode; the question before a switch; the settings under it with "Changed by you" and "Put back"; the list of sites to keep; the line about open pages, and whether a button reloads them; the two texts and their versions under About; the page of licences; the names of its settings | [EP1 to EP5](#52-privacy-and-protection), [EB4 and EB5](#57-about), [section 11](#11-names-and-storing). No button reloads open pages (EP3) |
| [The site button](site-button.md#15-proposed-follow-ups), follow-up 7 | `blocking.enabled`; the list of sites where blocking is off; the place that its three buttons lead to | [EP5 and EP6](#52-privacy-and-protection), [EL7](#32-the-rules) |
| [Permission prompts](permission-prompts.md#18-proposed-follow-ups), follow-up 2 | Its settings; the list of every answer for every host, with a way to remove one and all; the length before an allowance is taken back; for phase 4, a switch and "Reset" | [EP5, EP9 and EP10](#52-privacy-and-protection) |
| [The address field](address-field.md#12-proposed-follow-ups), follow-up 6 | The switch for suggestions and its wording, beside the engine; the list of engines | [Section 5.3](#53-search) |
| [Own requests](../own-requests.md#16-proposed-follow-ups), follow-up 2 | The table above | |
| [Own requests](../own-requests.md#16-proposed-follow-ups), follow-up 20 (changed with own requests, #233: a new row) | [Changed with own requests](#changed-with-own-requests), rows 1, 2 and 5 | |

## 2. Words used here

| Word | Meaning |
| --- | --- |
| Setting | One stored value that a person can change on the page, with a name such as `search.suggestions`. |
| List | A stored list that a person can shorten on the page: the sites to keep, the sites where blocking is off, the answers to sites, and the keys that were changed. |
| Usual value | The value a setting has when nobody has changed it. For the two checks it is the default of the release that made the profile ([EE4](#41-the-rules)); "off by default" and "on by default" in this document mean that, and not the default of the release that is running (changed with own requests, #233). The issue and the other specifications say "default". For the value of a setting the page uses neither word: it says "Put back". ("Default browser" is the system's name for another thing.) For the three settings that a mode sets, the usual value is the value of the mode that is on. |
| The mode | One of the two protection modes of [the first-run screen](../first-run.md#71-what-each-mode-sets): User-friendly, Privacy first. |
| Leaves the computer | As in [section 7.1 of the first-run screen](../first-run.md#71-what-each-mode-sets): what the browser sends, to anyone, because the setting has this value, beyond what loading a page the person asked for sends in any browser. This document also counts what a page can find out because of a setting, and says which of the two it is. |
| The makers, the host | As in [the specification of own requests](../own-requests.md#2-words-used-here): whoever builds and publishes the browser, and the one computer name that its own requests go to. |
| The two checks | The check for updates and the updating of the blocker's lists, with their switches `updates.automatic` and `blocking.update_lists`. |
| Profile | The folder in which the browser keeps one person's settings and data, for one account on the computer. |
| The file | `fixed-settings.json`, beside the program ([section 8](#8-one-file-for-every-account)). |
| The record | What the first-run screen writes into the profile ([its rule FR9](../first-run.md#31-the-rules)). |
| The page | The settings page. "A page" without more is a web page. |
| A question | A few lines with two answers that take the place of a control until one is given, as in [rule SD3 of the site button](site-button.md#57-the-sites-data). |

The rules are named by their subject:

| Letters | Subject | Section |
| --- | --- | --- |
| EL | The page and its layout | 3.2 |
| EE | Every setting | 4.1 |
| EG, EP, EQ, EV, EK, EY, EB | General; Privacy and protection; Search; Appearance; Keyboard; Accessibility; About | 5.1 to 5.7 |
| EF | Finding a setting | 6.1 |
| ER | Putting everything back | 7.1 |
| EA | The file for every account | 8.1 |
| EU | A profile that is older than the checks | 9.1 |
| EO | Using the page from the keyboard | 10.2 |
| EN | Names and storing | 11.1 |
| EX | Every word | 12 |
| ED | What a screen reader is given | 13 |
| ET | Tests | 14 |

Names such as `example.org` and `example.net` are reserved for documents and tests and belong to nobody. "(seen)" after a statement about another browser means that it comes from [the record of what was seen running](observations.md) on 10 December 2026, and not from a source.

## 3. The page

### 3.1 What it looks like

```text
+--------------------------------------------------------------------------------------------------------+
| [ Search settings                  ] [ Only settings that can send something ]                           |
|                                                                                                        |
| > General                  | General                                                                   |
|   Privacy and protection   |                                                                           |
|   Search                   |  When the browser starts                                                  |
|   Appearance               |   When the browser starts, open                            [ A new tab v ]|
|   Keyboard                 |       Sets what the browser opens when you start it; with the tabs of last|
|   Accessibility            |       time, their pages are loaded again, so those sites are contacted at |
|   About                    |       every start.                                                        |
|                            |       After an update or a crash your tabs come back, whichever is chosen.|
|                            |   Default browser                                                         |
|                            |       The default browser is the one that opens when you click a link in  |
|                            |       another program.                                                    |
|                            |       This is not your default browser.                                   |
|                            |       [ Make this the default browser ]                                   |
|                            |  Downloads                                                                |
|                            |   Save downloaded files in  C:\Users\ana\Downloads     [ Choose a folder ]|
|                            |       Files you download are saved in this folder.                        |
|                            |  New tab page                                                             |
|                            |   Show how much was blocked                                         [ On ]|
|                            |       The new tab page shows one line that counts the requests blocked in |
|                            |       the last 7 days, counted on this computer and sent nowhere.         |
|                            |  [ Put all settings back ]                                                |
+--------------------------------------------------------------------------------------------------------+
```

The folder is made up, and so is the answer of the system about the default browser. The drawing shows a new profile: every setting has its usual value, so nothing carries a mark.

### 3.2 The rules

**EL1. A tab.** Settings is a page of the browser's own, in a tab, at the address `about:settings`, with the title "Settings". "Settings" in [the menu](menu.md) opens it, and so do three buttons of the site button's panel (EL7). Firefox, Chromium, Brave and Edge use a tab, and Vivaldi a window of its own (seen). A window has at most one such tab: opening Settings where one is open goes to it.

**EL2. Three parts.** At the top the search field and, beside it, one button ([EF11](#61-the-rules)); the page has no drawn heading, but a screen reader still reads the heading "Settings". At the left a sidebar, shared with Bookmarks, History and Downloads (#548): "Library" (those three, with the number of bookmarks and of downloads) over "Settings" (the seven categories, with icons; "About" shows the version). To the right of the sidebar, the category that is shown, or the results of a search. In a window under 760 pixels wide the sidebar stands above the page on Bookmarks, History and Downloads, and under the search field and its button and above the category on Settings, as rows that wrap (the Library first, then the categories, without headings and counts), with a line under them, and the search field, the rows and the category scroll as one. A category is its heading, one sentence under it ([section 12.1](#121-the-words-of-this-document)) and cards of rows: at the left of a row the name, its sentence and, when it was changed, "Changed by you" with "Put back" on the line of that sentence (on a line of their own where there is no room); at its right the list, the switch or, for a row that opens something, an arrow, and the whole of such a row can be pressed. The sidebar is part of the page: in a wide window it does not scroll with the category (in a window too low for it, it scrolls by itself), and in both it shows the row that the keyboard has come to. It is not a panel of the window, which [decision 1 of the UX direction](../ux-direction.md#7-decisions-for-the-owner) rules out ([section 16](#16-for-the-owner-and-for-the-lawyer), note 2).

**EL3. Seven categories, in a fixed order,** which is that of [section 5.9 of the UX direction](../ux-direction.md#59-settings): General, Privacy and protection, Search, Appearance, Keyboard, Accessibility, About. One category is shown at a time. The page opens on General, unless a button opened it at a place (EL7) or the view of [section 9](#9-a-profile-that-is-older-than-the-checks) is shown. Showing a category changes nothing and sends nothing.

**EL4. Everything on the page was asked for.** A setting, a list, a button or a line is on the page because a specification asks for it, and the tables of section 5 name that specification in their last column. A thing that no specification asks for is not added here; it is asked for where it belongs first. Two things are this document's own proposals, and are marked as such where they stand: the button of [EF11](#61-the-rules) and the line of [EP7](#52-privacy-and-protection).

**EL5. Nothing on the page is there for the makers.** There is no account category and no sign-in. The page does not open on a request: the first group of General is what the browser opens at its start, and the default browser is a plain line in second place ([EG3](#51-general)). Nothing is marked as recommended, nothing is advertised, there are no "most searched" shortcuts, and no string mentions donations. For comparison: Firefox's settings opened on "Account and synchronisation", whose first panel read "Psst, Firefox isn't your default"; the first category of Chromium's is "You and Google"; Edge's opened on three buttons for signing in; and Vivaldi's showed "Donate!" in a corner (seen).

**EL6. Opening the page sends nothing.** Neither opening Settings, nor showing a category, nor typing in the search field causes a request: this is [principle 4 of the UX direction](../ux-direction.md#51-principles) and [rule UR6 of own requests](../own-requests.md#4-the-rules-about-the-list). Opening About checks nothing ([its rule UW7](../own-requests.md#71-the-rules)). One line of General needs a fact from the system, whether this is the default browser; asking the system for it sends nothing. Test ET2 watches for all of this.

**EL7. Where the buttons of the site button's panel lead.**

| Button | Opens Settings at | Focus |
| --- | --- | --- |
| "Change mode" ([section 5.4 of the site button](site-button.md#54-blocking)) | Privacy and protection | On the mode that is on |
| "Settings for all sites" ([its rule SD8](site-button.md#57-the-sites-data)) | Privacy and protection, the same place | The same |
| "Open settings", shown when blocking is off for all sites or not working | Privacy and protection, at "Blocking" | On the switch for blocking |
| The label "No place chosen" beside the site button, and "Choose a place" ([rule LQ3 of the research on the location](../location.md#61-with-the-usual-value); built with the question for the location, #375) | Privacy and protection, at "Your place" | On the button of the place |

Opened from the menu or by its key, the page starts with focus in the search field.

**EL8. Settings are the same in every window.** A change takes effect in every window at once ([EE5](#41-the-rules)), private windows included. Settings opened from a private window is the same page, with one line at the top: "Settings are the same in every window. A change you make here is kept after this private window is closed." The lists it shows are those of ordinary windows; what was answered or switched in private windows is forgotten with them ([rule PA9 of permission prompts](permission-prompts.md#41-the-rules), [rule SW6 of the site button](site-button.md#71-the-rules)) and is not listed.

**EL9. One address, whichever category is shown.** The address field shows `about:settings` for every category, because [its rule D11](address-field.md#32-the-rules) gives the browser's own pages an address of `about:` and one word. Going from one category to another is therefore no step for the Back button: Back leaves Settings, and Forward returns to the category that was shown. Whether the address should name the category, so that Back steps through categories and a category can be written down, is a question for that specification ([follow-up 7](#17-proposed-follow-ups)).

**EL10. It holds at every size.** The page works at 100%, 150% and 200% scaling and with the text size of [section 5.4](#54-appearance) at 200%: text wraps, the two columns become one, and nothing is cut off or needs scrolling sideways. Text that can be made twice as large without loss is what the W3C's guidelines ask for.[1]

### 3.3 The tree

Everything the page holds, printed by the model from the list that the tables of section 5 and the search are made from. A name in code is a setting or a list.

```text
General
  When the browser starts
    When the browser starts, open  [choice, `startup.open`]
  Default browser
    Default browser  [line]
  Downloads
    Save downloaded files in  [folder, `downloads.folder`]
    Ask where to save each file  [switch, `downloads.ask`]
  New tab page
    Show how much was blocked  [switch, `new_tab.blocked_count`]
    Your sites  [switch, `new_tab.sites`]
    Add sites I visit often  [switch, `new_tab.sites_often`]
    Search field  [switch, `new_tab.search`]
    Cards  [switch, `new_tab.cards`]
    Background  [choice, `new_tab.background`]
  Pages
    Run pages in processes of their own  [switch, `pages.separate_processes`; Windows only]
  Scrolling
    Scroll with the middle button  [switch, `scrolling.middle_button`]
  Network
    Proxy  [choice, `network.proxy`]
    Proxy server  [server, `network.proxy_server`]
    Sites that do not use the proxy  [list, `network.proxy_bypass`]
Privacy and protection
  Protection mode
    Protection mode  [choice, `protection.mode`]
  What this mode sets
    Cookies of a site shown inside another site  [choice, `cookies.third_party`]
    Cookies and site data on close  [choice, `site_data.clear_on_close`]
    Pages without encryption  [choice, `connections.https_only`]
    (Not shown: not shown until there is a protection to describe (rule FP6 of the first-run screen))  [choice, `fingerprinting.protection`]
  Sites to keep
    Sites to keep  [list, `site_data.keep_for_sites`]
  New tabs
    Sites that may open new tabs  [list, `windows.popup_sites`]
  Blocking
    Block ads and trackers  [switch, `blocking.enabled`]
    Sites where blocking is off  [list, `blocking.off_for_sites`]
    Keep the blocking lists up to date  [switch, `blocking.update_lists`]
  History
    Keep a list of the pages I visit  [switch, `history.keep`]
  What is kept on this computer
    Your data is in  [line with a button, `data.folder`]
  Clear what has been stored
    Clear browsing data  [action]
  What sites may ask for
    Use your location  [choice, `permissions.location`]
    Your place  [place, `location.place`]
    Where your location comes from  [choice, `location.source`; Windows and Linux only]
    Use your camera  [choice, `permissions.camera`]
    Use your microphone  [choice, `permissions.microphone`]
    Show notifications  [choice, `permissions.notifications`]
    Read your clipboard  [choice, `permissions.clipboard_read`]
    Take back an allowance that has not been used for  [choice, `permissions.take_back_after_weeks`]
    Your answers to sites  [list, the answers]
    (Not shown: phase 4: a switch for every site, and "Reset" (rule PV4 of permission prompts))  [switch, `protected video`]
Search
  Search engine
    Search engine  [choice, `search.engine`]
    Show suggestions from Brave Search as you type  [switch, `search.suggestions`]
Appearance
  Palette
    Palette  [choice of one, `appearance.palette`]
  Colours and text size
    Colours  [choice, `appearance.theme`]
    Text size of the browser's own windows  [choice, `appearance.text_size`]
  Show the bookmarks bar  [choice, `appearance.bookmarks_bar`]
  Draw pages with the graphics card  [switch, `appearance.graphics_card`]
Keyboard
  Commands and their keys  [list, `keys.changed`]
Accessibility
  Motion  [choice, `accessibility.motion`]
  Ask websites for less motion  [switch, `accessibility.motion_pages`]
  Stronger focus outline  [switch, `accessibility.strong_focus`]
  Contrast  [choice, `accessibility.contrast`]
  Zoom for web pages  [choice, `accessibility.zoom`]
About
  This version
    Version {version}  [line]
    Check now  [action]
    Check for updates automatically  [switch, `updates.automatic`]
    What is new in this version  [page]
  Terms and privacy
    Terms of use  [page]
    Privacy notice  [page]
  Licences
    Licences and notices  [page]
  Problems
    Report a problem  [action]
Put all settings back  [button, at the end of General]
```

Fifty things have a place on the page: thirty-five settings, five lists, and ten lines, buttons and pages (changed with the proxy, #539, the palette, #550, #852, #1126, #1227 and #2541). The button at the end of General is the last line of the tree and is not counted among them. A build shows those of the fifty that it can carry out ([EE10](#41-the-rules)). Two more have a place and are in no build yet. The tree names the kind of each thing; the tables of section 5 name its control.

### 3.4 Beside the other browsers

| Question | What others do | Ours |
| --- | --- | --- |
| A tab or a window? | Firefox, Chromium, Brave and Edge: a tab. Vivaldi: a window of its own. Mullvad Browser's settings have Firefox's layout (seen) | A tab (EL1) |
| Is there a search field? | At the top in three: "Find in Settings" in Firefox, "Search settings" in Chromium and Brave. Edge has "Search settings" with "Most searched" shortcuts, and Vivaldi a search field; where those two stand was not recorded (seen) | At the top, named "Search settings", with no shortcuts (EL5, [EF1](#61-the-rules)) |
| What comes first? | "Account and synchronisation" in Firefox, "You and Google" in Chromium, "Profiles" with three buttons for signing in in Edge, "Get started" in Brave, "General" in Vivaldi (seen) | What the browser opens when it starts (EL5) |
| How many categories? | Firefox listed twelve, Chromium and Edge fourteen each, Brave sixteen, Mullvad Browser eleven, and Vivaldi twenty-one and "Display All" (seen) | Seven (EL3) |
| Can everything be put back? | Chromium, Brave and Edge have a category "Reset settings" (seen). Chrome's help says of its reset that "Your saved bookmarks and passwords won't be deleted or changed."[5] Firefox has "Refresh", which "restores Firefox to its default state while keeping your essential data like bookmarks and passwords".[6] | One button at the end of General ([section 7](#7-putting-everything-back)) |
| Can an administrator fix a setting? | Firefox reads "a JSON file called policies.json" from a folder beside its program;[7] Chrome's help tells a person to look at the bottom of its menu: "If you see “Managed by your organization,” your browser is managed."[9] | One file, two switches ([section 8](#8-one-file-for-every-account)) |

## 4. Every setting

### 4.1 The rules

**EE1. A setting on the page is four things:** its name; its control, which shows the value in force in words; its sentence; and, when they apply, lines under it that say what follows from its state. All four are text on the page. Nothing a person needs is in a tooltip, behind an icon, or shown only when the pointer rests on something.

**EE2. One sentence says what it does.** The sentence is in plain words and speaks of what the person will notice. It is shown under the name whatever the state, so that a person can read what a switch would do before turning it; a design should speak "words, phrases, and concepts familiar to the user, rather than internal jargon".[4] The model fails if a sentence of this document is two sentences. One setting has a second line that is always there and states a separate fact ([EG2](#51-general)). Four things show the words of another specification, which are more than one sentence and are not shortened here: the two paragraphs of the modes ([rule FM11 of the first-run screen](../first-run.md#62-the-rules)), the two notes of the checks, which their specification made three and four sentences long on a judgement it states ([its section 10.3](../own-requests.md#103-the-words)), and "What is sent" under the switch for suggestions.

**EE3. If the browser sends something because of it, the sentence says what and to whom,** in both states. [Section 5.9 of the UX direction](../ux-direction.md#59-settings) asks this of the state that sends; this document asks it of both. Three kinds of thing say it elsewhere than in a sentence of their own: for the two checks and "Check now" the note that own requests fixed says it; a report says on its own page to whom it goes (#77); and the question of "Clear browsing data" says that open pages will be reloaded. Where nothing is sent and a page can find something out, the sentence says that: "a page can work out that it is zoomed". Where a thing changes only what a site that the person visits gets back or may keep (the three settings of the mode, the sites to keep, the answers), the sentence says what is decided, in words about what the person will notice, and names no receiver: the site is the one on screen. The table of [section 4.3](#43-what-can-leave) says of which kind each thing is. The column "What leaves the computer" of the tables of section 5 says for every thing what its sentence rests on. It is for the people who build and review; the page shows the sentence.

**EE4. One usual value in both modes, except where the mode sets it.** A mode gives values to four settings and to nothing else ([rules FP1 and FP2 of the first-run screen](../first-run.md#73-the-rules)); three of them are on the page. For every other setting the two columns of the tables are the same, and the model fails if they are not. No usual value is chosen in the makers' favour ([principle 7 of the UX direction](../ux-direction.md#51-principles)): where a setting outside the mode's three can send something, its usual value is the one that sends less. (Changed with own requests, #233: this sentence used to except the two checks, which were on in every new profile.) The usual value of each of the two checks is the default of the release that made the profile ([rule UO2 of own requests](../own-requests.md#91-the-rules)). Until a qualified lawyer has answered that specification's question 1 in writing, that is off for both, and the tables and drawings of this document show it so. In a profile made by a release that has a check on by default, on is that check's usual value, and the sentence about sending less has that one exception again. What becomes of such a switch under a later release whose default is off is left open there, and here ([its section 17](../own-requests.md#17-assumptions-and-limits)). In a profile that is older than the checks, off is the usual value (EU2).

**EE5. A change takes effect at once, and by itself does nothing drastic.** There is no "Save" and no "Apply", and nothing needs the browser to be started again. Changing a setting reloads no page, deletes nothing at that moment, and sends nothing at that moment ([rule UO6 of own requests](../own-requests.md#91-the-rules) says so of its switches). A change that leads to a deletion later asks first, in a question that says when and what ([EP2, EP4](#52-privacy-and-protection)). One such change does not ask and says at once what will follow, because it can be taken back in one step before anything is deleted: taking one site off "Sites to keep" ([EP5](#52-privacy-and-protection)). The W3C's guidelines ask that a person be told before a control does more than its own change,[1] and that there be a step to review and confirm before data is deleted.[1] A change that begins a sending says so in the sentence that is already under the control (EE3).

**EE6. Three kinds of control.** A switch, for on and off. A list that opens, for a choice among a few named values. And, for the mode alone, the two choices with their paragraphs. A folder has a button that opens the system's dialog. The proxy server is the one thing made of fields: a list for its kind and three fields to type into ([EG6](#51-general); changed with the proxy, #539). No value is chosen by moving through a control ([EO4](#102-focus-order)).

**EE7. A switch says its state by where its knob stands, and its label does not change.** The knob at the right, on a filled track, is on; at the left, on an empty track, is off, so that colour is not the only sign.[1] The word "On" or "Off" stands beside the switch (the design of the main window draws none: a difference from it), and a screen reader is told "on" or "off". The label is the same in both states: "it is critical the label on a switch does not change when its state changes".[2] The model fails if a label holds the word "on" or "off".

**EE8. Nothing is greyed.** A setting that cannot be changed here stays in the order of focus and says why ([EA4](#81-the-rules)); a setting that does not exist in this build is left out ([EE10](#41-the-rules)). This is [rule SK5 of the site button](site-button.md#92-focus).

**EE9. A setting that differs from its usual value says so, and can be put back.** It carries the words "Changed by you" and a button "Put back" (drawn as an underlined link), which gives it its usual value again: for the three settings of the mode, the value of the mode that is on. These are the words that [rule FC6 of the first-run screen](../first-run.md#81-the-rules) proposed for those three; this document uses them for every setting, so that one thing has one name everywhere.[1] "Put back" follows every rule of EE5: where the usual value leads to a deletion, it asks first. A setting that the file fixes carries its line ([EA4](#81-the-rules)) and neither the mark nor "Put back": the mark is for what the person did. A setting that the person changes back by hand loses the mark.

**EE10. What cannot be done is not shown.** A setting is on the page only in a build in which the browser does what the setting says; [rule FP4 of the first-run screen](../first-run.md#73-the-rules) says so of the mode's settings, and it holds for all. Where a thing waits for something that is specified elsewhere (a blocker, bookmarks, a question that is offered, a service that may be called, a copy that updates itself), the tables of section 5 name the condition in their last column. For every other thing the condition is the plain one: the build does what the sentence says. A thing that is not shown is not found by the search ([EF10](#61-the-rules)) and is no stop for the keyboard.

### 4.2 Why these rules

The page is where the browser keeps its promise that a person can see and control what leaves the machine, which is what [the UX direction's sketch](../ux-direction.md#44-who-it-is-for) of the person who is careful by profession needs first. That is why the sentence is always on screen (EE2), why it names the receiver (EE3), and why no value is changed by a slip of the hand (EE5, EO4). The other half is restraint: a setting is a thing to read, to test and to explain, so there are as few as the specifications ask for (EL4).

### 4.3 What can leave

Every thing on the page because of which something leaves the computer, or because of which a site gets or can find out something it otherwise would not. The button "Only settings that can send something" shows these and no others ([EF11](#61-the-rules)).

| Category | Setting or button | Kind | What leaves the computer because of it |
| --- | --- | --- | --- |
| General | When the browser starts, open | The browser sends | With "A new tab": nothing. With "The tabs of last time": the pages of those tabs are asked for again from their sites when the browser starts |
| General | Proxy | The browser sends | "No proxy": requests go to the sites themselves. Otherwise every request and name lookup of this browser goes to the proxy, whose operator sees which sites are contacted (changed with the proxy, #539) |
| General | Proxy server | The browser sends | The same, to the server written here; the user name, and the password when the proxy asks, are sent to it unencrypted (changed with the proxy, #539) |
| General | Sites that do not use the proxy | The browser sends | The sites of the list are contacted directly, so they see the internet address, and their names go to the system's resolver (changed with the proxy, #539) |
| Privacy and protection | Cookies of a site shown inside another site | A site gets or can find out | User-friendly: an embedded site gets back only the cookies it set while shown inside this same site. Privacy first: an embedded site gets no cookies. Nothing to the makers, in either |
| Privacy and protection | Cookies and site data on close | A site gets or can find out | User-friendly: on a later visit a site gets its own cookies back, which is how it keeps a person signed in. Privacy first: after the browser was closed, a site gets no cookie from before. Nothing to the makers, in either |
| Privacy and protection | Pages without encryption | A site gets or can find out | User-friendly: what goes to and from such a page can be read on the network on the way. Privacy first: the try with encryption goes to the same host that was asked for; nothing goes out without encryption until the person agrees. Nothing to the makers, in either |
| Privacy and protection | Sites to keep | A site gets or can find out | Nothing to the makers. On a later visit a site on the list gets its own cookies back |
| Privacy and protection | Block ads and trackers | The browser sends | On: nothing because of the setting; a blocked request is not sent. Off: requests to advertising and tracking services are sent to those services, as in a browser without blocking |
| Privacy and protection | Sites where blocking is off | The browser sends | Nothing to the makers. On the sites of the list, requests to advertising and tracking services are sent to those services |
| Privacy and protection | Keep the blocking lists up to date | The browser sends | On: about once a day, a request for the index and, when there are newer lists, for the lists file, to the makers' host, which sees the internet address and the time. Off: nothing |
| Privacy and protection | Clear browsing data | The browser sends | Nothing is sent by the clearing. After cookies and site data are cleared, the open pages are loaded again, so their sites are contacted, as when a page is reloaded |
| Privacy and protection | Your place | A site gets or can find out | Nothing is sent to find your location. A site you allow is told where the place is, and nothing else |
| Privacy and protection | Where your location comes from | The system finds the position, and what it sends is its maker's | With "A place you choose": nothing. With "This computer's location service", the words of rule LS2 of [the research on the location](../location.md#63-with-the-systems-service) for the system that the browser runs on: on Windows, what Microsoft says that the computer sends to Microsoft; on Linux, that services on the internet may be asked, which ones being set on the computer |
| Privacy and protection | Your answers to sites | A site gets or can find out | Nothing is sent: the list is on this computer. A site with a row "always allowed" gets the thing without a question |
| Search | Search engine | The browser sends | The text of a search, to the search engine, when you press Enter, with what any site learns from a visit: the internet address, and what the browser tells every site about itself |
| Search | Show suggestions from Brave Search as you type | The browser sends | Off: nothing. On: the text typed so far, to the search engine's suggestion service, each time it changes, with the internet address and the name and version of the browser |
| Accessibility | Ask websites for less motion | A site gets or can find out | Nothing is sent. Every page can tell that you asked for less motion (changed with #852) |
| Accessibility | Zoom for web pages | A site gets or can find out | Nothing is sent. A page can work out the zoom from the sizes it measures |
| About | Check now | The browser sends | When pressed: the request for the index and, when there is a newer version, for it, and for newer lists while the lists' switch is on, to the makers' host, which sees the internet address and the time |
| About | Check for updates automatically | The browser sends | On: about once a day, a request for the index and, when there is a newer version, for it, to the makers' host, which sees the internet address and the time; a download shows the kind of computer. Off: nothing, until "Check now" is pressed |
| About | Report a problem | The browser sends | Nothing when the button is pressed. A report goes out only when you send it, as #77 specifies |

Twenty-two of forty-nine (changed with the proxy, #539, the palette, #550, and #852). The third column says of which kind each is: the browser sends something that it otherwise would not, or a site that the person visits gets or can find out something. Nothing in the table goes to the makers except the two checks and "Check now"; where a report goes is #77's to say. The rest is what sites and search engines get. What the browser sends that no setting governs (the pages a person opens, a crash report after a yes) is not in this table: the privacy notice says it, and [section 11.1 of own requests](../own-requests.md#111-the-facts) lists the facts the notice is held against.

## 5. The seven categories

The table that opens each of the sections 5.1 to 5.7 was printed by the model. "Usual value" is the value in a profile that nobody has changed. The last column names the specification that asks for the thing, and the condition under which it is shown at all.

### 5.1 General

| Name | On the page | Its sentence | Usual value in User-friendly | In Privacy first | What leaves the computer | Asked for by |
| --- | --- | --- | --- | --- | --- | --- |
| `startup.open` | When the browser starts, open (choice) | Sets what the browser opens when you start it; with the tabs of last time, their pages are loaded again, so those sites are contacted at every start. | `new_tab`: A new tab | `new_tab`: A new tab | With "A new tab": nothing. With "The tabs of last time": the pages of those tabs are asked for again from their sites when the browser starts | [the UX direction](../ux-direction.md#53-the-tab-model), section 5.3: "whether an ordinary start reopens yesterday's tabs is a setting"; section 5.9, "start-up" |
| default browser | Default browser (line) | The default browser is the one that opens when you click a link in another program. |  |  | Nothing | [the UX direction](../ux-direction.md#59-settings), section 5.9, "default browser", and section 4.1: "it stays available in settings" |
| `downloads.folder` | Save downloaded files in (folder) | Files you download are saved in this folder. | the system's folder for downloads, for this account | the system's folder for downloads, for this account | Nothing | [the UX direction](../ux-direction.md#59-settings), section 5.9, "downloads folder" |
| `downloads.ask` | Ask where to save each file (switch) | Each file you download waits in the downloads panel, with its name and folder, until you choose Save. Nothing is fetched while it waits. | `off`: Off | `off`: Off | Nothing | [Downloads](downloads.md), rule DL3 (issue #348) |
| `new_tab.blocked_count` | Show how much was blocked (switch) | The new tab page shows one line that counts the requests blocked in the last 7 days, counted on this computer and sent nowhere. | `on`: On | `on`: On | Nothing | [the UX direction](../ux-direction.md#55-the-new-tab-page), section 5.5: the line "can be hidden". Shown when the new tab page has that line, which waits for the blocker |
| `new_tab.sites` | Your sites (switch) | The new tab page shows your sites in a row, and the button that adds one. | `on`: On | `on`: On | Nothing | issue #2661 |
| `new_tab.sites_often` | Add sites I visit often (switch) | The new tab page shows, after the sites you pinned, the ones you visit often, read from the history on this computer. | `on`: On | `on`: On | Nothing | issue #2662: nothing is fetched for a tile. None with the history off |
| `new_tab.search` | Search field (switch) | The new tab page has a field that searches with the chosen search engine or opens an address. | `on`: On | `on`: On | Nothing | issue #2661 |
| `new_tab.cards` | Cards (switch) | The new tab page shows how much was blocked and the pages that were closed last, each where there is something to show. | `on`: On | `on`: On | Nothing | issue #2661 |
| `new_tab.background` | Background (choice) | The drawn picture behind the new tab page. A computer without a graphics card shows one plain colour instead. Neither is shown in high contrast or in a private window. | `night`: Night | `night`: Night | Nothing | issue #2661 |
| `pages.separate_processes` | Run pages in processes of their own (switch) | A page that fails then usually does not end the whole browser, and the browser uses more memory. This does not protect you from a harmful page. It takes effect when you next start the browser. | `on`: On | `on`: On | Nothing | [the process split](../process-split/README.md), issue #2584. Shown on Windows |
| `scrolling.middle_button` | Scroll with the middle button (switch) | A click with the middle mouse button on a page shows a sign, and the page moves the way you move the pointer from it. | `on`: On (Windows); elsewhere `off`: Off | the same | Nothing | issue #1227 |
| `network.proxy` | Proxy (choice) | Decides whether this browser connects to sites itself or sends everything, names included, through a proxy, which then sees which sites you contact. | `none`: No proxy | `none`: No proxy | `none`: nothing more. `system`, `manual`: every request and name lookup goes to the proxy | [the design of proxy settings](../proxy.md), sections 2 and 5 (changed with the proxy, #539) |
| `network.proxy_server` | Proxy server (server) | The proxy that everything is sent to when you set one; your user name and password reach it unencrypted. | none | none | To this server: every request. It cannot read pages that use encryption | [the design of proxy settings](../proxy.md), rules XP6 and XP9. Shown with `manual` (changed with the proxy, #539) |
| `network.proxy_bypass` | Sites that do not use the proxy (list) | These sites are contacted directly, so they see your internet address and your system looks up their names. | empty | empty | To the listed sites, directly | [the design of proxy settings](../proxy.md), rule XP7. Shown with `manual` (changed with the proxy, #539) |

**EG1. What the browser opens when it starts.** A new tab, or the tabs of last time; [section 5.3 of the UX direction](../ux-direction.md#53-the-tab-model) makes it a setting and leaves the usual value to a specification. It is "A new tab", in both modes, which is a judgement. Bringing back yesterday's tabs loads their pages again without the person having asked for them that day, and shows them to whoever starts the browser next; Mozilla's help says of the like in Firefox: "If someone else uses your computer, they may be able to access sites you were logged into."[11] Firefox restores a session "automatically when it starts or only when you request it", as the person chooses;[11] Chrome offers "Continue where you left off" beside opening the New Tab page;[12] Brave and Vivaldi came set to continue (seen). Whether a tab that is brought back loads its page at once or when it is first shown belongs to the row of tabs ([follow-up 13](#17-proposed-follow-ups)); the sentence is true either way for the tab in front.

**EG2. Tabs come back after an update or a crash, whichever is chosen.** [Section 5.3 of the UX direction](../ux-direction.md#53-the-tab-model) says so, and a second line under the setting says it, always. Where cookies and site data are deleted at close, the tabs come back signed out, except on the sites to keep ([rule FC9 of the first-run screen](../first-run.md#81-the-rules)).

**EG3. The default browser is a line that states a fact, and one button.** The line says "This is your default browser." or "This is not your default browser."; in the second case a button, "Make this the default browser", stands beside it. Both lines are drawn alike, in the colour of ordinary text, with no mark, no colour of warning and no question: [the UX direction](../ux-direction.md#512-updates-and-attention) lets the browser ask once, on the welcome page, and never again. Firefox's settings said "Psst, Firefox isn't your default" in their first panel (seen), which is its own help's wording too.[10] Where the system does not let a program make itself the default, the button opens the system's own settings and its description says so; Firefox does the same on Windows: "it will open the Windows Settings Default apps panel".[10] It is no stored setting of the browser's, and putting everything back does not touch it.

**EG4. The downloads folder** is the system's folder for downloads until the person chooses another. Whether to ask each time where a file goes is not asked for by any specification, and is not here.

**EG5. The line on the new tab page** that counts what was blocked can be hidden ([section 5.5 of the UX direction](../ux-direction.md#55-the-new-tab-page)); this is the switch. Hiding the line does not stop the counting that [the site button's panel](site-button.md#54-blocking) shows for a page. It does stop the count of the last seven days that the line shows, and removes the numbers that were kept.

**EG7. Scrolling with the middle button** (issue #1227) is one switch in the group "Scrolling". It is on by default on Windows, where other browsers do this, and off elsewhere, where the middle button usually pastes. Opening a link with the middle button does not depend on it.

**EG6. Network: the proxy.** (changed with the proxy, #539) The group "Network" is the last of General. `network.proxy` has three values: "No proxy" (the usual one), "The system's proxy settings" and "A proxy you set". Under the second, a line says what was read from the system: the server, or that the system names none and the browser connects directly, or why it cannot be used. Where a proxy can be used for `http:` or `https:` addresses only (as where only `http_proxy` is set), the line says for which, and that nothing is sent to the others. On Linux a further line says that only the environment variables are read. Under the third stand `network.proxy_server` (the kind, "HTTP" or "SOCKS5"; the server; the port; a user name, which may be empty) and `network.proxy_bypass`. A server typed with its port, `server:port`, fills both fields. The password is no setting: it is asked for when the proxy wants it and kept until the browser is closed. It is asked for on the page of the load that the proxy refused, with a field and "Use this password", and only where a user name is set; without one the page says that the proxy refused. A user name holds no colon, so that no password can be typed into it and written to the file. A server that is not complete is kept as typed and pages fail until it is complete: the choice never falls back to "No proxy". A choice takes effect at once (EE5): open connections are closed and pages that were loading fail. Going from either of the two back to "No proxy", by the choice or by "Put back", asks first, with focus on "Cancel", because sites see the internet address from then on. "Remove" on a site of the list takes it off without asking. A profile that holds no choice, where the environment names a proxy, is shown and behaves as "The system's proxy settings" ([section 5 of the design](../proxy.md#5-the-systems-settings)). A choice is written to the file when it is made, "No proxy" too. When the file is there and cannot be read, or holds a value of `network.proxy` that is not known, pages do not load: the page says why, no value is chosen, and a choice made there holds until the browser is closed; "No proxy" asks the same question first. The same settings hold in private windows. While the choice is one of the two proxy choices and a proxy or a refusal comes of it, certificates on Windows are checked by the browser alone ([rule XP14 of the design](../proxy.md#3-rules), issue #585), and the person loses two things, which the description of the setting says: **a certificate that was revoked is not noticed**, and **a site whose server leaves out its intermediate certificate does not load**, although it may load with no proxy. A root certificate that a workplace installed still works. While the choice is "A proxy you set", or "The system's proxy settings" and the system names one, a line under it says on every system: "Programs that open a download do not use the browser's proxy." (#1664).

### 5.2 Privacy and protection

| Name | On the page | Its sentence | Usual value in User-friendly | In Privacy first | What leaves the computer | Asked for by |
| --- | --- | --- | --- | --- | --- | --- |
| `protection.mode` | Protection mode (choice) | The two paragraphs of the first-run screen, from the same strings (`uf_1` to `pf_warning`, without `uf_2` and `pf_2`: changed with #2390) | none: the person chose it | none: the person chose it | Nothing | [the first-run screen](../first-run.md#81-the-rules), rules FC1 to FC5 and FM11; [the site button](site-button.md#54-blocking), "Change mode" |
| `cookies.third_party` | Cookies and data of embedded sites (choice) | Whether a site shown inside another site, like an ad or a video, can use cookies and keep data there. Private windows always refuse it. | `blocked`: Refused | `blocked`: Refused | Refused: an embedded site gets no cookies and keeps no data. Allowed: it can tell that it is the same person on every site that shows it. Nothing to the makers, in either | issue #2390 (changed with #2390: not set by the mode) |
| `cookies.third_party_sites` | Sites where embedded sites are allowed (list) | On these sites, embedded sites can use cookies and keep data, because you allowed it in the panel of the site button. | empty | empty | Nothing to the makers. On the sites of the list, embedded sites get their cookies | issue #2390 |
| `windows.popup_sites` | Sites that may open new tabs (list) | On these sites, pages can open tabs without a click, because you allowed it in the panel of the site button. Clearing your answers to sites empties this list too. | empty | empty | Nothing to the makers. A site on the list can open tabs without a click, and their pages are then loaded | [new tabs](new-tabs.md#when-a-tab-may-be-opened), rule NT7, issue #2511. "Remove" and "Remove all" as in EP5; removing counts at once, in open pages too. "Remove all" asks: "On these sites, a page will need a click again to open a tab." An empty list says "No site may open tabs without a click." A private window's answers are never on it |
| `site_data.clear_on_close` | Cookies and site data on close (choice) | Deleting them signs you out of every site except those you choose to keep. | `off`: Kept | `on`: Deleted, except for sites you choose to keep | User-friendly: on a later visit a site gets its own cookies back, which is how it keeps a person signed in. Privacy first: after the browser was closed, a site gets no cookie from before. Nothing to the makers, in either | [the first-run screen](../first-run.md#81-the-rules), rule FC6 and section 15; [the UX direction](../ux-direction.md#59-settings), "what to clear and when". Shown as above |
| `connections.https_only` | Pages without encryption (choice) | Opens at once, or only after you agree. | `off`: Opened, marked "Not secure" | `on`: Tried with encryption first; opened without it only after you agree | User-friendly: what goes to and from such a page can be read on the network on the way. Privacy first: the try with encryption goes to the same host that was asked for; nothing goes out without encryption until the person agrees. Nothing to the makers, in either | [the first-run screen](../first-run.md#81-the-rules), rule FC6 and section 15. Shown as above |
| `fingerprinting.protection` | Not shown: not shown until there is a protection to describe (rule FP6 of the first-run screen) |  | `standard` | `strict` | Nothing | [the first-run screen](../first-run.md#73-the-rules), rule FP6 |
| `site_data.keep_for_sites` | Sites to keep (list) | Cookies and site data of these sites are kept when the rest is deleted at close; what other sites shown inside them have stored is not. | empty | empty | Nothing to the makers. On a later visit a site on the list gets its own cookies back | [the first-run screen](../first-run.md#81-the-rules), rule FC8 |
| `blocking.enabled` | Block ads and trackers (switch) | On every site, unless you turn it off for one in its site panel. | `on`: On | `on`: On | On: nothing because of the setting; a blocked request is not sent. Off: requests to advertising and tracking services are sent to those services, as in a browser without blocking | [the site button](site-button.md#13-settings-this-specification-needs), section 13, and "Open settings" in its section 5.4. Shown when the browser has a blocker |
| `blocking.off_for_sites` | Sites where blocking is off (list) | On these sites nothing is blocked, so their advertising and tracking services are contacted; you turned blocking off for them in the panel of the site button. | empty | empty | Nothing to the makers. On the sites of the list, requests to advertising and tracking services are sent to those services | [the site button](site-button.md#71-the-rules), rule SW9 and section 13. Shown when the browser has a blocker |
| `blocking.update_lists` | Keep the blocking lists up to date (switch) | The note `lists_note` of own requests, three sentences, as it stands there | `off`: Off | `off`: Off | On: about once a day, a request for the index and, when there are newer lists, for the lists file, to the makers' host, which sees the internet address and the time. Off: nothing | [own requests](../own-requests.md#91-the-rules), rules UO1 to UO5 and section 10.2. Shown when the browser has a blocker |
| `history.keep` | Keep a list of the pages I visit (switch) | Keeps the pages you visit in a list on this computer, for the history page and the address field; when it is off no page is added, and the list that is there stays until you delete it. | `on`: On | `on`: On | Nothing | [the history](history.md), rules HI2 and HI3 (issue #358). Shown when the browser keeps a list |
| `data.folder` | Your data is in (line, with "Open the folder") | Bookmarks, history, settings and what websites store are kept in this folder, on this computer. |  |  | Nothing | [the data folder](data-folder.md), rule DF10 (EP13) |
| clear data | Clear browsing data (button) | History, cookies, cached files |  |  | Nothing is sent by the clearing. Pages that are open keep what they have until they are loaded again | [the UX direction](../ux-direction.md#59-settings), section 5.9, "what to clear and when". The form is that of [the history page](history.md), section 3 (EP8) |
| `permissions.location` | Use your location (choice) | Decides whether a site may ask to use your location; with "No site may ask", every request is refused without a question. | `ask`: Sites ask first | `ask`: Sites ask first | Nothing because of the setting. With "Sites ask first", a site gets the thing only after you allow it | [permission prompts](permission-prompts.md#16-settings-this-specification-needs), section 16. Shown when the question for that kind is offered (rule PQ3 of permission prompts) |
| `location.place` | Your place (place) | What sites that you allow are told when they ask for your location. Nothing is sent to find it. | none | none | Nothing is sent to find your location. A site you allow is told where the place is, and nothing else | [the research on the location](../location.md#8-settings-this-needs), rules LP1 and LP2, and rule EP11. Shown when the window answers for positions itself |
| `location.source` | Where your location comes from (choice) | Decides where the position comes from that sites you allow are told: the place you chose, or this computer's location service, which finds it. | `place`: A place you choose | `place`: A place you choose | The words of rule LS2 of the research on the location, for Windows or for Linux (`set_leaves_windows`, `set_leaves_linux`); nothing with `place` | [the research on the location](../location.md#8-settings-this-needs), rules LO1, LO5 and LS1, and rule EP12. Shown on Windows and on Linux, and in no build of another system |
| `permissions.camera` | Use your camera (choice) | Decides whether a site may ask to use your camera; with "No site may ask", every request is refused without a question. | `ask`: Sites ask first | `ask`: Sites ask first | Nothing because of the setting. With "Sites ask first", a site gets the thing only after you allow it | [permission prompts](permission-prompts.md#16-settings-this-specification-needs), section 16. Shown when the question for that kind is offered (rule PQ3 of permission prompts) |
| `permissions.microphone` | Use your microphone (choice) | Decides whether a site may ask to use your microphone; with "No site may ask", every request is refused without a question. | `ask`: Sites ask first | `ask`: Sites ask first | Nothing because of the setting. With "Sites ask first", a site gets the thing only after you allow it | [permission prompts](permission-prompts.md#16-settings-this-specification-needs), section 16. Shown when the question for that kind is offered (rule PQ3 of permission prompts) |
| `permissions.notifications` | Show notifications (choice) | Decides whether a site may ask to show notifications; with "No site may ask", every request is refused without a question. | `ask`: Sites ask first | `ask`: Sites ask first | Nothing because of the setting. With "Sites ask first", a site gets the thing only after you allow it | [permission prompts](permission-prompts.md#16-settings-this-specification-needs), section 16. Shown when the question for that kind is offered (rule PQ3 of permission prompts) |
| `permissions.clipboard_read` | Read your clipboard (choice) | Decides whether a site may ask to read your clipboard; with "No site may ask", every request is refused without a question. | `ask`: Sites ask first | `ask`: Sites ask first | Nothing because of the setting. With "Sites ask first", a site gets the thing only after you allow it | [permission prompts](permission-prompts.md#16-settings-this-specification-needs), section 16. Shown when the question for that kind is offered (rule PQ3 of permission prompts) |
| `permissions.take_back_after_weeks` | Take back an allowance that has not been used for (choice) | An "Always allow" that has not been used for this long is taken back, and the site has to ask again. | `8`: 8 weeks | `8`: 8 weeks | Nothing | [permission prompts](permission-prompts.md#61-the-rules), rule PU9 and section 16 |
| the answers | Your answers to sites (list) | Every site you have answered with "Always allow" or "Block", with what it asked for. | empty | empty | Nothing is sent: the list is on this computer. A site with a row "always allowed" gets the thing without a question | [permission prompts](permission-prompts.md#41-the-rules), rules PA8 and PA11, section 16 and follow-up 2 |
| protected video | Not shown: phase 4: a switch for every site, and "Reset" (rule PV4 of permission prompts) |  | `on` | `on` | Nothing | [permission prompts](permission-prompts.md#10-protected-video-in-phase-4), rule PV4 |

A made-up state, to show the parts: Privacy first, with deleting at close turned off by hand, one site to keep, one site where blocking is off, and two answers. The drawing leaves out the group "Clear what has been stored" and the six settings above the list of answers.

```text
+----------------------------------------------------------------------------+
| Privacy and protection                                                     |
|                                                                            |
|   ( ) User-friendly                                                        |
|       You stay signed in to sites when you close the browser. A site shown |
|       inside another site, such as an embedded video, cannot use its       |
|       cookies to follow you from one site to the next. A page without      |
|       encryption opens, marked "Not secure".                               |
|   (o) Privacy first                                                        |
|       Every time you close the browser, cookies and site data are deleted, |
|       so you are signed out of every site. A site shown inside another     |
|       site cannot store cookies at all. A page without encryption opens    |
|       only after you agree.                                                |
|       Some sites will not work properly, and some logins will not be kept. |
|  What this mode sets                                                       |
|   Cookies of a site shown inside another site                              |
|                                              [ Not stored and not sent v ] |
|       Whether an embedded site, like a video, can keep cookies there.      |
|   Cookies and site data on close                                [ Kept v ] |
|       Deleting them signs you out of every site except those you choose    |
|       to keep.                                                             |
|       Changed by you   [ Put back ]                                        |
|   Pages without encryption                                 [ Ask first v ] |
|       Opens at once, or only after you agree.                              |
|   Sites to keep                                                            |
|       Cookies and site data of these sites are kept when the rest is       |
|       deleted at close; what other sites shown inside them have stored is  |
|       not.                                                                 |
|       This list is used only while cookies and site data are deleted at    |
|       close.                                                               |
|       example.org                                               [ Remove ] |
|       [ Add a site ]  [ Remove all ]                                       |
|  Blocking                                                                  |
|   Block ads and trackers                                            [ On ] |
|       On every site, unless you turn it off for one in its site panel.     |
|   Sites where blocking is off                                              |
|       On these sites nothing is blocked, so their advertising and tracking |
|       services are contacted; you turned blocking off for them in the      |
|       panel of the site button.                                            |
|       example.net                                               [ Remove ] |
|       [ Remove all ]                                                       |
|   Keep the blocking lists up to date                               [ Off ] |
|       About once a day, this browser asks its makers' server for newer     |
|       lists of ads and trackers to block. The request is the same from     |
|       every copy of this browser and says nothing about you. The server    |
|       sees the internet address it comes from, as every server does.       |
|       Lists from 2 March 2027                                              |
|       The lists are not being updated. Ads and trackers that are newer     |
|       than 2 March 2027 may not be blocked.                                |
|  What sites may ask for                                                    |
|   Your answers to sites                                                    |
|       Every site you have answered with "Always allow" or "Block", with    |
|       what it asked for.                                                   |
|       meet.example.net   Use your camera   always allowed       [ Remove ] |
|       news.example.org   Show notifications   blocked           [ Remove ] |
|       [ Remove all ]                                                       |
+----------------------------------------------------------------------------+
```

**EP1. The mode is the first control,** as [rule FC1 of the first-run screen](../first-run.md#81-the-rules) asks: the same two names and the same two paragraphs as on that screen, from the same strings ([its rule FM11](../first-run.md#62-the-rules)), neither marked or praised. It is where "Change mode" and "Settings for all sites" lead (EL7).

**EP2. Switching to Privacy first asks first; so does a switch while a setting of the mode carries the mark of a change made by hand.** These are [rules FC4 and FC6 of the first-run screen](../first-run.md#81-the-rules), and the model asks that screen's model which case applies. The question stands in the page, in the place of the two modes, with focus on "Cancel":

```text
+----------------------------------------------------------------------------+
| Switch to Privacy first?                                                   |
| Nothing is deleted now. When you next close the browser, cookies and       |
| site data of every site are deleted, and you are signed out of every       |
| site. To stay signed in to a site, add it to "Sites to keep" before you    |
| close the browser.                                                         |
| These settings, which you changed by hand, will follow the mode again:     |
| Pages without encryption.                                                  |
|                                   [ Cancel ]   [ Switch to Privacy first ] |
+----------------------------------------------------------------------------+
```

The drawing shows a person in User-friendly who had turned on, by hand, the asking before a page without encryption. The heading, the first lines and the two answers are the words that rule FC4 proposed, taken as they are; the model looks them up in that document. The last line is there only because the person changed a setting of the mode by hand, and it names that setting. Each of the three settings has two values, so a value set by hand is always the value of the other mode: the switch does not change it, it takes its mark away, and the line says what is true, that the setting follows the mode again. A switch to User-friendly asks nothing unless there is such a setting to name.

**EP3. After a switch, two lines.** The first says which mode is on and what happens at close: "User-friendly is on. Cookies and site data are kept when you close the browser.", or the like for Privacy first. The second is the line of [rule FC5](../first-run.md#81-the-rules): "Pages that are open follow the new mode fully after they are reloaded." Both are said to a screen reader without moving focus. That rule left open whether a button should reload the open pages. There is none: reloading every tab can lose what a person has typed into a page, which is the risk that [section 7.2 of the site button](site-button.md#72-why-it-reloads-at-once-and-what-that-risks) names for one tab, and a person can reload the page that matters to them. The two lines stand once, as a status under the row of the mode, and are not said a second time at the top of the page (W9 of [the research plan](../research-plan.md#74-what-a-walk-through-the-window-showed)).

**EP4. Under the mode, what it sets.** The three settings stand under the heading "What this mode sets", with the names and the values of the first-run screen's comparison, in the shorter words of the design where it has them ("Cookies and site data on close"; "Kept apart per site" and "Ask first" on the closed lists, with the full phrase in the list's entry and for a screen reader). Each can be changed alone (rule FC6). Turning on "Deleted, except for sites you choose to keep" by hand asks first, with the heading "Delete cookies and site data at every close?" and the same lines as the question of EP2, because it sets the same deletion going. The fourth setting of the mode, for fingerprinting, has no row until there is a protection to describe ([rule FP6](../first-run.md#73-the-rules)).

**EP5. Three lists, each with "Remove" and "Remove all".**

| List | A row is | Entries come from | "Remove all" asks first, and says |
| --- | --- | --- | --- |
| Sites to keep ([rule FC8](../first-run.md#81-the-rules)) | A site name | "Add a site" here, which takes a site name or an address and keeps the site name | "While cookies and site data are deleted at close, these sites will be signed out when you next close the browser." |
| Sites where blocking is off ([rule SW9 of the site button](site-button.md#71-the-rules)) | A site name | The switch in the site button's panel, and nowhere else | "Blocking will be on again on these sites. Pages that are open follow this after they are reloaded." |
| Your answers to sites ([rules PA8 and PA11 of permission prompts](permission-prompts.md#41-the-rules)) | A host, what it asked for, and "always allowed" or "blocked" | The questions that sites ask | "Sites you blocked will be able to ask again, and sites you allowed will have to ask again." |

"Remove" on one row asks nothing, as in the panel ([rule PL3](permission-prompts.md#81-the-rules)): it takes one thing away, at once, in every tab, and stops a use that is going on. Taking a site off "Sites to keep" while cookies and site data are deleted at close leads to a deletion at the next close. It does not ask either: it says at once, without moving focus, "example.org will be signed out when you next close the browser, unless you add it again before then.", and the line stays under the list. That is a judgement: the site can be added again before anything is deleted. "Remove all" empties a list that may have taken months to grow and cannot be brought back, so it asks, with focus on "Cancel". A list that is empty says so in one line. While nothing is deleted at close, the list of sites to keep carries the line "This list is used only while cookies and site data are deleted at close.", since it is kept for the day the person switches back (rule FC8). "Allow this time" is not in the list of answers: it is not kept ([rule PA4](permission-prompts.md#41-the-rules)).

**EP6. Blocking: the switch, the list, and the lists' own switch.** "Block ads and trackers" turns blocking off for every site, after which the site button's panel says "Blocking is turned off for all sites." Turning it does not reload open pages; after a change, a line under it says "Pages that are open follow this after they are reloaded." Under the list of sites stands the switch `blocking.update_lists` with the note, the date and the line for "off" of [section 10.2 of own requests](../own-requests.md#10-what-the-person-sees), unchanged. It is the first of the two switches that issue #79 asks for; the second is under About ([EB2](#57-about)). The usual value of both is the default of the release that made the profile, which is off today ([EE4](#41-the-rules); changed with own requests, #233); in a profile that is older than the checks it is off ([EU2](#91-the-rules)).

**EP7. When the lists could not be updated.** [Rule UV4 of own requests](../own-requests.md#62-the-rules) puts a line under About after 14 days without a check that worked although a switch is on. A copy that someone else updates has no switch under About and can still fetch lists (changed with own requests, #233: this used to say "still fetches lists"), and a person who looks at blocking does not look at About. So the same fact is also said here, under the date of the lists, while the lists' switch is on: "The lists could not be updated since {date}." The string is this document's, and proposed to that specification ([follow-up 5](#17-proposed-follow-ups)). (Changed with the blocker's lists, #222.) The line also covers lists that the index names and that cannot be put to use, so it says a wider fact than the line under About. A lists file that arrives as the index names it and fails a later check is not put to use, and the date of the lists stays as it was; for the timing of own requests that check has worked all the same ([rule BC10 of the blocker's lists](../blocker-lists.md#71-the-rules)). `about_failed` therefore stays silent for a copy in that state, and without this note the line here would never be shown either. The line is shown, while the lists' switch is on, after 14 days in which no check ended with the lists that the index names in use, unless the index names lists older than those in use. That covers three cases: no check worked; the lists file that the index names failed a check of [section 7 of that specification](../blocker-lists.md#7-what-the-browser-checks-before-it-uses-a-file); or that file was not fetched, because the index names it as too large or because this version could not use it when it came before ([its section 7.4](../blocker-lists.md#74-before-a-file-is-fetched)). `{date}` is the day of the last check that did end with the lists that the index named in use.

**EP13. Where the data is** (issue #1126). The group "What is kept on this computer" of Privacy and protection states the folder that the window keeps things in and has "Open the folder"; where nothing is kept it says so and has no button ([the data folder](data-folder.md), rule DF10).

**EP8. "Clear browsing data" opens the form of the history page, and deletes only what is chosen.** The button shows the history page with its form that clears browsing data open ([the history page](history.md), rules CL1 to CL5), as Ctrl+Shift+Delete and the button of that page do. It asks for a time, with the last hour first, and has five boxes, none ticked: "History", "Cookies and site data", "Cached files", "The list of downloads" and "Your answers to sites"; under them it says that bookmarks, settings and files are not touched. "Clear" with no box ticked changes nothing and says "Choose what to clear."; the button is not greyed (EE8). Cookies and site data, cached files and the answers are cleared for every site, the sites to keep included, whatever the time, and the form says so under each of them: the engine does not say when they were made. The open pages are **not** reloaded (an earlier version of this rule said they would be, for the reason that [rule SD5 of the site button](site-button.md#57-the-sites-data) gives for one site): reloading every tab loses what a person typed, and the engine does not say which page was the answer to a form that was sent; the line afterwards says that pages keep what they have until they are loaded again. It clears what ordinary windows stored ([its rule SD7](site-button.md#57-the-sites-data)). The sentence beside the button names no box, so that it is true of any of them. "When" is the setting of EP4.

**EP9. Permissions by kind, and how long an unused allowance lasts.** One list that opens for each kind, with the two values "Sites ask first" and "No site may ask", and the length of [rule PU9 of permission prompts](permission-prompts.md#61-the-rules). There is no value that allows a kind for every site ([its section 16](permission-prompts.md#16-settings-this-specification-needs)). A kind has a row only when its question is offered at all: the location, for one, is not offered until it has a source and a sentence about what finding a position sends ([its rule PQ3](permission-prompts.md#32-the-rules)), and that sentence then belongs in the row's sentence here (EE3). While a kind is set to "No site may ask", an answer that allows stays in the list and is not used ([section 16 of permission prompts](permission-prompts.md#16-settings-this-specification-needs)); its row says "Not used while no site may ask for this."

**EP10. Two things have a place and are not shown.** The row for fingerprinting (EP4), and for phase 4 the switch that turns protected video off for every site with its "Reset" ([rule PV4 of permission prompts](permission-prompts.md#10-protected-video-in-phase-4)). Their words are written when they are built.

**EP11. The place that sites are told** (issues #373 and #374). "Your place" is a row of "What sites may ask for", under "Use your location", with the sentence of [the research on the location](../location.md#62-every-word) (`set_place_says`): "What sites that you allow are told when they ask for your location. Nothing is sent to find it." It says what leaves the computer, as EE3 asks. The row shows the place as it is kept, or "No place chosen", and a button, "Choose a place" or "Change the place", that opens a field; Enter, or the button, which is then "Use this place", keeps what was typed, and Escape leaves the field and keeps nothing. What may be typed is the table of [section 5.4 of that research](../location.md#54-what-may-be-typed): two numbers, the latitude first, with a dot for the decimals and a comma and a space or spaces between them, and no more than three decimals kept, which the row shows. What cannot be read is refused whole with `place_bad`, and a number beyond 90 or 180 with `place_beyond`; what was typed stays in the field, under which the line stands as a status. A town from the list of the build is the other way to choose a place (issue #374; the list is in [`preck/shell/data/towns`](../../../preck/shell/data/towns/README.md), data from GeoNames, and finding a town reads it in memory and sends nothing): the field is named "Town, or coordinates" (`place_field`), the beginning of a name that is typed lists the towns whose names begin so, the largest first and at most eight, as buttons under the field, Down and Up move over them, and Enter or a click picks one; the place is then kept as the list shows the town, for example "Tampere, Finland" (a region stands between the name and the country where two towns of a country have one name), and a page is told the point that the list has for it, accurate to 10 km. A name that is typed and not picked chooses nothing: Enter on it puts the arrow keys on the first town and keeps nothing, and where no town begins so and a letter was typed the line `place_none_found` stands under the field, as a status. Capital letters, the marks on letters ("zurich" finds "Zürich") and the number of spaces between words do not matter to the search. "Put back" and "Put all settings back" give the place its usual value, which is none (ER3, rule LQ3 of the research). It is the same in both modes and in every window (EL8), and the row can be opened from outside (EL7). Whether a site is asked at all is `permissions.location`, which is shown with the question for the location (#375); until then a site that asks is refused without a question, so the row is true of sites that the person allows, of which there are none yet.

**EP12. Where the position comes from** (issue #376). "Where your location comes from" is a row of "What sites may ask for", under "Your place", a choice with two values, "A place you choose" (the usual value, in both modes) and "This computer's location service" (`set_source_name`, `set_source_place`, `set_source_system`), with the sentence `set_source_says`. Beside it, as EE3 asks, stands what leaves the computer with the second value, in the words for the system that this copy runs on (`set_leaves_windows`, `set_leaves_linux`), so that the choice is made with them in view. The row is shown on Windows and on Linux and in no build of another system (EE10), and a profile that holds `system` where the row is not shown is read as `place`. Choosing a value asks nothing of the system (rule LS3 of [the research on the location](../location.md#63-with-the-systems-service)); sites that were allowed under the other value are asked again (rule LO5), which "Put all settings back" says in its question when it takes the value from `system` to `place` (`source_reset_warning`, under ER4's row). Searching for "location", "gps", "position", "geolocation", "where i am", "place", "system", "windows", "geoclue" or "source" finds it.

### 5.3 Search

| Name | On the page | Its sentence | Usual value in User-friendly | In Privacy first | What leaves the computer | Asked for by |
| --- | --- | --- | --- | --- | --- | --- |
| `search.engine` | Search engine (choice) | What you type in the address field that is not an address is sent to this search engine when you press Enter. | `brave`: Brave Search | `brave`: Brave Search | The text of a search, to the search engine, when you press Enter, with what any site learns from a visit: the internet address, and what the browser tells every site about itself | [the address field](address-field.md#53-the-engine-is-a-setting), sections 5.3 and 5.4, and section 10 |
| `search.suggestions` | Show suggestions from Brave Search as you type (switch) | Each letter you type in the address field is sent to Brave Search as you type it, before you press Enter. | `off`: Off | `off`: Off | Off: nothing. On: the text typed so far, to the search engine's suggestion service, each time it changes, with the internet address and the name and version of the browser | [the address field](address-field.md#6-the-switch-for-suggestions-from-the-search-engine), section 6, and section 10. Shown when it is known that the engine's suggestion service may be called (follow-up 12 of the address field) |

**EQ1. The engine is chosen from the list of engines,** each with the one honest line that [section 5.3 of the address field](address-field.md#53-the-engine-is-a-setting) gives it in the file of engines. That line is the file's, and is not a string of this document. The list and its lines are in [search-engines.md](search-engines.md) (issue #2666): the window shows every engine at once, each in one row with a circle, its letter, its name, one short sentence and the badge of its level; the engine in use is marked "In use" and is in view when the category opens (issue #2689). "Details" opens, for one engine at a time, why it has its level, what it says it keeps, where its results come from, the company's country, the date and a button to its policy. Under the list stands "How we decide" with the three questions.

**EQ2. The switch for suggestions stands beside the engine,** with the label, the sentence and the two paragraphs behind "What is sent" of [section 6.2 of the address field](address-field.md#62-the-wording), unchanged; the model looks each of them up in that document. The label and the sentence name the engine that is set. With an engine that has no suggestion address the switch cannot be turned on, and says "Example Search does not offer suggestions." Changing the engine turns the switch off and says "Turned off because the search engine changed." Whether an engine's suggestion service may be called by this browser at all is not yet known; Brave Search's address is looked at when suggestions are built ([follow-up 12 of that specification](address-field.md#12-proposed-follow-ups)). Until it is, the switch can be built and tested; its row in the table above names that as the condition under which it is shown (EE10), which is this document's reading.

**EQ3. Nothing else.** No engine is put first for money, there is no row of partner engines, and no "search with" keywords: none is asked for.

### 5.4 Appearance

| Name | On the page | Its sentence | Usual value in User-friendly | In Privacy first | What leaves the computer | Asked for by |
| --- | --- | --- | --- | --- | --- | --- |
| `appearance.palette` | Palette (four circles, one chosen) | Sets which palette the browser's own windows are drawn in; web pages are not told. | `fjord`: Fjord | `fjord`: Fjord | Nothing | the palette ([palette.md](palette.md#3-the-palettes-and-the-variants), issue #550) |
| `appearance.theme` | Colours (choice) | Sets the colours of the browser's own windows; web pages are not changed. | `system`: The same as the system | `system`: The same as the system | Nothing | [the UX direction](../ux-direction.md#59-settings), section 5.9, "light, dark or the system's" |
| `appearance.text_size` | Text size of the browser's own windows (choice) | Makes the text of tabs, menus, panels and the browser's own pages larger, on top of the size the system sets; it does not change web pages. | `100`: 100% | `100`: 100% | Nothing | [the UX direction](../ux-direction.md#59-settings), section 5.9, "text size" |
| `appearance.bookmarks_bar` | Show the bookmarks bar (choice) | The bookmarks bar is a row of your bookmarks under the toolbar. | `new_tab`: On the new tab page only | `new_tab`: On the new tab page only | Nothing | [the UX direction](../ux-direction.md#52-layout), section 5.2: "unless the person asks for it always". Shown when the browser has bookmarks |
| `appearance.graphics_card` | Draw pages with the graphics card (switch) | Makes scrolling smoother where the card's driver has been tried with this browser. Turn it off if pages look wrong or the browser ends by itself. It takes effect when you next start the browser. | `on`: On | `on`: On | Nothing | issue #2541. Shown on Windows and Linux |

**EV0. The palette is one of four,** each with its name, one sentence and a small sample of its background, surface, raised and accent colours ([palette.md](palette.md#3-the-palettes-and-the-variants)). A new profile has Fjord. A change shows at once, without a restart. A value in the file that is not one of the four is Fjord. **Pages are not told which palette is on:** nothing of it reaches the engine, so it cannot help to tell one person from another; `etc/ci/check_pages_not_told_palette.py` holds this. While Windows has a contrast theme on, the page says that the system's colours are used.

**EV1. Colours: the system's, light or dark.** The usual value follows the system. Kaamos is dark only: while it is chosen, this choice is greyed, a line says why, and the value that was chosen is kept for the other palettes. **Pages are not told** today: the engine answers every page as before, whatever is chosen, and the sentence says so (EE3). Telling pages light or dark, so that a page with a dark version matches the window, was intended and is not built. A preference of this kind is one of the things by which sites tell browsers apart: the W3C's draft says: "Media features that reflect operating system preferences are a fingerprinting risk".[14] Whether to tell them, and whether Privacy first should then tell every page "light", belongs with the first protection against fingerprinting ([rule FP6 of the first-run screen](../first-run.md#73-the-rules); [follow-up 19](#17-proposed-follow-ups)).

**EV2. Text size is for the browser's own windows.** It makes the text of tabs, menus, panels and the browser's own pages larger, in four sizes up to 200%, on top of what the system's scaling does. It does not change web pages: those have Zoom, under Accessibility. The UX direction names "text size" here and "zoom" there, and this is how this document divides them, which is a judgement.

**EV3. The bookmarks bar** is shown on the new tab page only, unless the person asks for it always ([section 5.2 of the UX direction](../ux-direction.md#52-layout)). The row comes with bookmarks.

There is no setting for where the tabs are (decision 1), and none for a theme of colours beyond the four palettes.

### 5.5 Keyboard

| Name | On the page | Its sentence | Usual value in User-friendly | In Privacy first | What leaves the computer | Asked for by |
| --- | --- | --- | --- | --- | --- | --- |
| `keys.changed` | Commands and their keys (keys) | Every command of the browser with the keys that carry it out; a key you change works at once, in every window. | empty: every command has its own keys | empty: every command has its own keys | Nothing | [the UX direction](../ux-direction.md#511-keyboard-and-accessibility), section 5.11: "a settings page for changing keys"; section 5.9, "every command and its keys" |

**EK1. One list: every command, with its keys.** The page draws on the one list of commands that [section 5.11 of the UX direction](../ux-direction.md#511-keyboard-and-accessibility) asks for and that the window already has ([section 15](#15-what-this-needs-from-the-browsers-engine-and-the-window)). Which commands there are, their names, their groups and their own keys are #73's. The search finds a command by its name and by its keys ([section 6.3](#63-searches-worked)). Firefox has such a page since its version 147, which its help calls experimental, with a search field, a way to delete a shortcut and a button that restores the defaults;[13] one of its stated uses is to "eliminate conflicts with other software".[13]

**EK2. Changing a key is done by pressing it.** "Change" beside a key, or "Add a key" at the end of a command's keys, makes the row wait, with the line "Press the new keys, or Escape to cancel." The next keys pressed are taken, if EK3 to EK6 allow. A command can have several keys, and none: "Remove" beside a key takes it away, except from the four commands of EK6. A change works at once, in every window.

**EK3. A key needs Ctrl or Alt with it, or is a function key.** A letter, a digit or a sign, alone or with Shift, is what a person types into a page, and cannot be a command of the browser. The W3C's guidelines ask of shortcuts made of such keys alone that they can be turned off or remapped;[1] this browser has none.

**EK4. No two commands share a key.** If the keys belong to another command, the row says whose, and offers "Use it here instead" and "Cancel". The first takes the keys away from the other command.

**EK5. Keys that the system keeps are refused,** with a line that says so. Which those are on each system is #73's to list.

**EK6. Four commands keep their keys:** going to the next and the previous control, pressing the control that has the keyboard, and Escape. Settings itself is used with them, and a person who gave one away could not get back to mend it. Their rows say "These keys cannot be changed: Settings itself is used with them."

**EK7. A command whose keys differ from its own carries the mark** "Changed by you", with "Put back" (EE9). Putting everything back gives every command its own keys again ([ER3](#71-the-rules)).

| # | Command | Keys pressed | Taken | The row then says | Its keys afterwards | Why |
| --- | --- | --- | --- | --- | --- | --- |
| 1 | Settings | Ctrl+, | yes |  | Ctrl+, | A command with no key gets one (EK2) |
| 2 | Go to the address | Ctrl+E | yes |  | Ctrl+L, Alt+D, Ctrl+E | A command can have several keys; this is its third |
| 3 | New tab | Ctrl+L | no | Ctrl+L is used by "Go to the address". | Ctrl+T | The keys belong to another command: the row says whose, and asks (EK4) |
| 4 | New tab, then "Use it here instead" | Ctrl+L | yes |  | Ctrl+T, Ctrl+L | "Use it here instead": the other command loses the keys, so that no two share them |
| 5 | Reload | R | no | R cannot be used: a key needs Ctrl or Alt with it, or must be a function key. | F5, Ctrl+R | A letter alone would be typed into pages (EK3) |
| 6 | Reload | Shift+R | no | Shift+R cannot be used: a key needs Ctrl or Alt with it, or must be a function key. | F5, Ctrl+R | Shift alone does not make a letter a command (EK3) |
| 7 | Reload | F9 | yes |  | F5, Ctrl+R, F9 | A function key needs nothing with it (EK3) |
| 8 | Back | Alt+F4 | no | Alt+F4 is kept by the system. | Alt+Left | The system closes the window with these keys (EK5) |
| 9 | Go to the next control | Ctrl+J | no | These keys cannot be changed: Settings itself is used with them. | Tab | Settings itself is used with Tab (EK6) |
| 10 | New tab | Tab | no | Tab cannot be used: a key needs Ctrl or Alt with it, or must be a function key. | Ctrl+T | Tab is not of a kind that can be used, and belongs to a command whose keys are fixed (EK3, EK6) |

The commands are those of the window as it is today, with two more that the examples need; the keys are made up where the window has none. Beyond these ten rows the model tries 462 changes, in an order of its own, and fails if two commands ever share a key, if a change that was refused changed anything, or if one of the four fixed commands lost its key.

### 5.6 Accessibility

| Name | On the page | Its sentence | Usual value in User-friendly | In Privacy first | What leaves the computer | Asked for by |
| --- | --- | --- | --- | --- | --- | --- |
| `accessibility.motion` | Motion (choice) | With less motion, the browser's own windows do not slide or fade, and what shows that a page is loading stands still; web pages are not changed. | `system`: The same as the system | `system`: The same as the system | Nothing. Pages are told only by `accessibility.motion_pages` (changed with #852) | [the UX direction](../ux-direction.md#59-settings), section 5.9, "motion" |
| `accessibility.motion_pages` | Ask websites for less motion (switch) | Asks every web page to show less motion, which not every page does. Every page can tell that you asked, and few people do, so it helps to recognise you. | `off`: Off | `off`: Off | Nothing is sent. Every page can tell that you asked for less motion | issue #852 (changed with #852) |
| `accessibility.strong_focus` | Stronger focus outline (switch) | Draws a thicker outline, in two colours, around the control that the keyboard is on, in the browser's own windows. | `off`: Off | `off`: Off | Nothing | [the UX direction](../ux-direction.md#59-settings), section 5.9, "focus" |
| `accessibility.contrast` | Contrast (choice) | Draws the browser's own windows in high-contrast colours, also when the system does not ask for them; web pages are not changed. | `system`: The same as the system | `system`: The same as the system | Nothing. Pages are not told: the engine answers every page that no wish is known | [the UX direction](../ux-direction.md#59-settings), section 5.9, "contrast"; section 5.11, the variant for high-contrast themes |
| `accessibility.zoom` | Zoom for web pages (choice) | Opens every web page larger or smaller by this much; a page can work out that it is zoomed. | `100`: 100% | `100`: 100% | Nothing is sent. A page can work out the zoom from the sizes it measures | [the UX direction](../ux-direction.md#59-settings), section 5.9, "zoom" |

**EY1. Motion.** With "Reduce motion" the browser's own windows do not slide or fade, and the line that shows a page is loading is drawn still; that a page is loading is still shown, in the reload button and in words. The W3C's guidelines ask that motion set off by what a person does can be turned off unless it is essential.[1] The usual value follows the system. **This setting tells pages nothing;** the sentence therefore says "web pages are not changed". Telling them is a setting of its own, EY5 (changed with #852).

**EY5. Asking websites for less motion** (changed with #852). `accessibility.motion_pages` is off in a new profile: pages are told nothing, and `prefers-reduced-motion` answers `no-preference`. On, every page and frame is answered `reduce`, at once and without being loaded again, in every window, private ones included. The browser never switches it on by itself: such preferences, the same draft says, "reflect affordances for a range of special needs",[14] and a site learns of one. When the system asks for less motion and the setting is off, a line under it says "Your system asks for less motion. Websites are not told unless you turn this on."; nothing appears elsewhere. The system is read on Windows only, as for EY1. The setting is found by "motion" and "animation".

**EY2. A stronger focus outline.** The window always shows where the keyboard is ([principle 8 of the UX direction](../ux-direction.md#51-principles)). The switch makes that outline thicker and draws it in two colours, so that it shows on any background. The W3C's stricter measure for such an outline is "a 2 CSS pixel thick perimeter";[1] Edge has a like switch, whose outline is "black and white".[15] How thick, and which colours, is #82's. It is for the browser's own windows; the sentence says so.

**EY3. Contrast.** The window follows the system's contrast themes ([section 5.11 of the UX direction](../ux-direction.md#511-keyboard-and-accessibility)). "High contrast" draws the browser's own windows in the high-contrast colours of #82 also where the system has no such theme set, as on Linux. Microsoft describes its contrast themes as made "to improve legibility, reduce visual fatigue, and support users who rely on high visual separation between foreground and background content", and warns: "Do not confuse contrast themes with light and dark themes."[16] Pages are not told, for the reason of EY1.

**EY4. Zoom for web pages** is the size at which every page opens, from 50% to 300%. Edge has the like under Accessibility: "Select the desired zoom level from the drop-down menu for Page zoom".[15] A page can work out that it is zoomed, and the sentence says so (EE3). Zooming one page with the keys or the menu, and whether that is remembered for its site, belongs with the commands (#73).

### 5.7 About

| Name | On the page | Its sentence | Usual value in User-friendly | In Privacy first | What leaves the computer | Asked for by |
| --- | --- | --- | --- | --- | --- | --- |
| the version | Version {version} (line) | None: the line states a fact. Under it, when they apply: `about_newest`, `about_waiting`, `about_last` and `about_failed` of own requests |  |  | Nothing | [own requests](../own-requests.md#101-about), section 10.1 and rule UV4 |
| check now | Check now (button) | None of its own: the note of the switch under it says what a check sends |  |  | When pressed: the request for the index and, when there is a newer version, for it, and for newer lists while the lists' switch is on, to the makers' host, which sees the internet address and the time | [own requests](../own-requests.md#71-the-rules), rule UW6. Shown not in a copy that someone else updates (rule UO8 of own requests), and not where the file fixes updates to off (EA5) |
| `updates.automatic` | Check for updates automatically (switch) | The note `updates_note` of own requests, four sentences, as it stands there | `off`: Off | `off`: Off | On: about once a day, a request for the index and, when there is a newer version, for it, to the makers' host, which sees the internet address and the time; a download shows the kind of computer. Off: nothing, until "Check now" is pressed | [own requests](../own-requests.md#91-the-rules), rules UO1 to UO5 and section 10.1. Shown not in a copy that someone else updates (rule UO8 of own requests) |
| what is new | What is new in this version (button) | Lists what changed in this version; it comes with the browser, and opening it fetches nothing. |  |  | Nothing | [the UX direction](../ux-direction.md#512-updates-and-attention), section 5.12: "what changed is in About" |
| the terms | Terms of use (button) | The terms of use of this browser, in every version, with the one you accepted marked. |  |  | Nothing | [the first-run screen](../first-run.md#52-the-rules), rules FN7 and FN13 |
| the privacy notice | Privacy notice (button) | The privacy notice of this browser, in every version, with the one you were shown marked. |  |  | Nothing | [the first-run screen](../first-run.md#52-the-rules), rules FN7 and FN13 |
| licences | Licences and notices (button) | The licences and notices of every part of this browser, and the address of its source code. |  |  | Nothing | [the first-run screen](../first-run.md#52-the-rules), rule FN7, and issue #179 |
| report a problem | Report a problem (button) | Opens a report that you can read in full before anything is sent. |  |  | Nothing when the button is pressed. A report goes out only when you send it, as #77 specifies | [the UX direction](../ux-direction.md#59-settings), section 5.9, "how to report a problem"; the report itself is #77's |

```text
+----------------------------------------------------------------------------+
| About                                                                      |
|                                                                            |
|  This version                                                              |
|   Version 1.4.2                                                            |
|       This is the newest version.                                          |
|       Last checked: today, 09:40                                           |
|   [ Check now ]                                                            |
|   Check for updates automatically                                  [ Off ] |
|       About once a day, this browser asks its makers' server whether there |
|       is a newer version, and downloads it if there is. The question is    |
|       the same from every copy of this browser and says nothing about you. |
|       A download shows only which kind of computer it is for. The server   |
|       sees the internet address it comes from, as every server does.       |
|       Automatic checks are off. This browser learns of security fixes only |
|       when you press "Check now".                                          |
|   [ What is new in this version ]                                          |
|       Lists what changed in this version; it comes with the browser, and   |
|       opening it fetches nothing.                                          |
|  Terms and privacy                                                         |
|   [ Terms of use ]                                                         |
|       The terms of use of this browser, in every version, with the one you |
|       accepted marked.                                                     |
|   [ Privacy notice ]                                                       |
|       The privacy notice of this browser, in every version, with the one   |
|       you were shown marked.                                               |
|  Licences                                                                  |
|   [ Licences and notices ]                                                 |
|       The licences and notices of every part of this browser, and the      |
|       address of its source code.                                          |
|  Problems                                                                  |
|   [ Report a problem ]                                                     |
|       Opens a report that you can read in full before anything is sent.    |
+----------------------------------------------------------------------------+
```

The version, the day and the time are made up. (Changed with own requests, #233.) The switch is off, as in every profile made today, with its line for "off" under it. The two lines under the version are there because the person pressed "Check now" that morning.

**EB1. The version, and what is known about a newer one.** The lines are those of [section 10.1 of own requests](../own-requests.md#101-about): the version that is running; "This is the newest version." or the line that a newer one has been downloaded; "Last checked: ..."; and, after 14 days without a check that worked although a switch is on, "Updates could not be checked since {date}." ([its rule UV4](../own-requests.md#62-the-rules)). "Check now" stands with them. It is the one control of the page that sends something to the makers when it is pressed, and its place beside the note of EB2 says what; while the lists' switch is on it asks for newer lists as well ([rule UO4 of own requests](../own-requests.md#91-the-rules)). Showing About presses nothing (EL6).

**EB2. The switch for updates** stands under the version with its note, and with the line for "off" while it is off, all in the words of [section 10.3 of own requests](../own-requests.md#103-the-words). Where the file fixes it to off, a line of this document stands in the place of that line ([EA4](#81-the-rules)). It is the second of the two switches that issue #79 asks for. In a copy that someone else updates there is neither switch nor "Check now", and the line "Updates for this copy come from where you installed it." takes their place ([its rule UO8](../own-requests.md#91-the-rules)). Nothing beside either switch urges: no dot and no reminder ([its rule UO5](../own-requests.md#91-the-rules)), and no colour and no "recommended" (EX4). The usual value of the switch is the default of the release that made the profile, which is off today ([EE4](#41-the-rules); changed with own requests, #233); in a profile that is older than the checks it is off ([EU2](#91-the-rules)).

**EB3. What is new in this version** opens in place: a short list that comes with the browser. [Section 5.12 of the UX direction](../ux-direction.md#512-updates-and-attention) says that no page opens after an update and that what changed is in About. Opening it fetches nothing.

**EB4. The two texts, in every version.** "Terms of use" and "Privacy notice" open the browser's two pages `about:terms` and `about:privacy` ([rule FN7 of the first-run screen](../first-run.md#52-the-rules)). Each page has, under its text, the list of versions that [its rule FN13](../first-run.md#52-the-rules) asks for, the oldest first as that rule has it: the identifier, the day from which the version applies, and the line that says what changed, which is legal wording and comes with the version. Whether a version is "a change that matters" in the sense of [its rule FR11](../first-run.md#31-the-rules) is held in the list and is not shown as a word of its own, since the line that says what changed is where a person learns it; that is a judgement. Two rows are marked from the record: the terms the person last accepted, "You accepted this version on {date}.", and the notice they were last shown, "You were shown this version on {date}.", with "in the installer" in brackets where the installer asked. The two sentences state what the record holds and nothing more; they are for the lawyer to read ([section 16](#16-for-the-owner-and-for-the-lawyer)). That rule left open whether an earlier version can be read in full in the browser. Here it can: each row has "Read". A person should be able to read what they accepted without a network and without visiting the makers' website, which would show the makers the address they come from. It means that every build carries every version, which is for #178 to arrange ([follow-up 15](#17-proposed-follow-ups)).

**EB5. Licences and notices** opens the page that [rule FN7](../first-run.md#52-the-rules) and issue #179 ask for, which begins with the address of the source code.

**EB6. "Report a problem"** opens the report of #77, which shows what it holds before anything is sent. Where a report goes, and where a person reports a problem with the browser itself and not with a site, is #77's ([follow-up 2](#17-proposed-follow-ups)).

**EB7. Not under About:** a way to help, a line about donations (decision 4), a link to a shop or to social media, a rating, a newsletter. If the file of section 8 has an entry that is not used, About says so under the version ([EA2](#81-the-rules)).

### 5.8 Left out on purpose

Settings that nobody asks for are left out. These are things a reader might look for.

| Left out | Why | Revisit |
| --- | --- | --- |
| A language | The first release is English only (decision 7). The search says so | When a second language is decided |
| An account, sync | There is none ([section 5.9 of the UX direction](../ux-direction.md#59-settings)). The search says so | If sync is ever built |
| A switch for telemetry | There is no telemetry, and no specification describes any; the roadmap's privacy commitments say "No telemetry by default". The search says so | If any is ever proposed |
| A switch for crash reports | A report is asked about after a crash, each time ([section 5.12 of the UX direction](../ux-direction.md#512-updates-and-attention)) | When #177 is specified, if it asks for one |
| Where the tabs are | Decision 1 | |
| A choice of blocking lists, or of a level of blocking | Both modes block the same ([section 7.4 of the first-run screen](../first-run.md#74-why-these-values)); one lists file holds every list ([rule UV6 of own requests](../own-requests.md#62-the-rules)) | With #222 |
| The host, the key, or how often a check is made | [Section 14 of own requests](../own-requests.md#14-settings-this-specification-needs): there is no setting for them | |
| The half second, the five seconds and the other fixed times of a permission question | [Section 16 of permission prompts](permission-prompts.md#16-settings-this-specification-needs) | |
| Hiding the number on the site button; the order of its panel | [Section 13 of the site button](site-button.md#13-settings-this-specification-needs) | When someone needs them |
| A site that opens `mailto:` links | [Permission prompts](permission-prompts.md#35-not-this-component) left it to this document. The engine keeps that kind of registering turned off ([section 15](#15-what-this-needs-from-the-browsers-engine-and-the-window)), so there is nothing to set | When it is turned on |
| Fonts for web pages, a home page, a second search engine for private windows, zoom for single sites | No specification asks | When one does |
| A page of every hidden setting of the engine | No specification asks, and a setting without a sentence breaks EE2 | |
| Saving the settings to a file, or reading them from one | No specification asks. The settings are in one readable file in the profile (EN2) | |

## 6. Search

### 6.1 The rules

**EF1. One field, at the top, named "Search settings".** It searches as the person types; there is no button to press and no Enter to wait for.

**EF2. A text is taken as its words.** Capitals and accents are ignored, and anything that is not a letter or a digit divides: "User-friendly" is two words, "example.org" is two, "Ctrl+L" is two. An apostrophe with its "s" is dropped.

**EF3. A setting is found when every word typed begins a word of it,** in any order. What counts as the setting's words: its name; its sentence; the lines it can show under itself; the words of its values; the name of its group and of its category; the entries of a list; for the commands, their names and keys; and its other words (EF4). Where a name or a sentence holds the engine's name, that name is searched. Of the two paragraphs behind "What is sent" the first is searched and the second is not: it lists what is not sent, and would find the switch for "cookies" and "history". So any one word of a name or of a description finds its setting, which is what the issue asks; and the beginning of a word is enough, so that a person need not finish typing or know whether the page says "cookie" or "cookies". The model tries each of the 1,196 words of names, sentences and other words by itself, and fails if one does not find its setting.

**EF4. Other words.** The page avoids the words of the trade: it says "a site shown inside another site" and "the internet address". People who know those words type them. Each setting therefore has a short list of other words by which it is also found: "third party", "IP", "shortcut", "dark mode", and American spellings among them. [Section 6.4](#64-other-words) has the lists. They are searched and never shown. They are judgements, and the usability test (#81) should feed them.

**EF5. The results are the settings themselves, in the order of the page.** Each is shown as it stands in its category, under the names of its category and its group, and works there: a switch can be turned in the results. Above them one line says how many were found, "4 settings match "ip".", and is said to a screen reader without moving focus.[1] It counts every thing that was found, a button or a list as well, and calls them settings. The words that matched are marked by weight, not by colour alone.[1] A setting found by a line that is folded away, such as "What is sent", is shown with that line open. Where a list or the commands are found by one of their rows, the rows that match are shown and the others are left out. The order is that of the page and not an order of merit, so that a setting stands near the ones it belongs with and a person who has seen the page once finds their way; what is seen need not be remembered.[4] That is a judgement.

**EF6. Nothing found is said in words:** "No setting matches "xyzzy"." The category that was shown before is not shown under it.

**EF7. For eight subjects the page says why there is no setting.** A person who types "language" and finds nothing learns nothing; [principle 6 of the UX direction](../ux-direction.md#51-principles) asks for a plain sentence where the browser cannot do a thing. [Section 6.5](#65-no-setting) has the words, the sentences, and what makes each true. Each sentence is shown after the line of EF5 or EF6, above the results, and is said with it, when the typed words begin the words of one of its phrases. There is none for donations: the browser does not mention them (decision 4).

**EF8. The button "Put all settings back" is found too.** It is not a setting, so it is not among the results and is not counted in the line; it is shown under them when the typed words are among "reset", "restore", "default", "factory", "original", "undo" or the button's own words.

**EF9. Escape clears the search** and puts focus in the field; the category that was shown before the search is shown again.

**EF10. What is not shown is not found:** a setting of a later phase, a row whose question is not offered, the switch for updates in a copy that someone else updates, "Check now" where the file fixes updates to off. A setting that the file fixes is found, also by the words "administrator", "managed", "locked" and "policy" ([EA6](#81-the-rules)).

**EF11. One button shows what can leave.** Beside the field stands "Only settings that can send something"; a screen reader is also given the description "Show the settings that can send something from this computer". It shows those of the twenty-two things (changed with the proxy, #539, and #852) of [section 4.3](#43-what-can-leave) that this copy shows, as a search does, under the heading "Settings that can send something from this computer". It is a proposal of this document for the person who wants to see in one place what leaves the machine; it needs nothing that the search does not have, and it can be dropped without touching anything else.

**EF12. The search sends nothing and keeps nothing.** It is done on the computer (EL6). What was typed is not stored, not offered again, and gone when the tab is closed.

### 6.2 Why beginnings of words, and why no ranking

Three ways of matching were weighed. Whole words only would fail the person who types "cook" or "updat". Any run of letters anywhere would find "Motion" for "ion" and bury the answer. Beginnings of words is what a person expects of a field that answers while they type, and it makes the issue's criterion a thing a test can check word by word. No word is left out as too common: "the" finds most of the page, and does no harm. Ranking by how well a setting matches was not taken, because with a few dozen settings the whole of a result fits on a screen, and a fixed order is one thing fewer to explain.

### 6.3 Searches, worked

For a profile with one site to keep, one site where blocking is off and two answers; rows 16 and 17 are the same word in a copy whose file fixes the switch for updates, and in one whose file does not.

| # | Typed | Finds | Said, and shown above the results | Why |
| --- | --- | --- | --- | --- |
| 1 | `dark` | Appearance: Colours | 1 setting matches "dark". | A word of a value (EF3) |
| 2 | `friendly` | Privacy and protection: Protection mode | 1 setting matches "friendly". | Part of a name that is written with a hyphen |
| 3 | `third party` | Privacy and protection: Cookies of a site shown inside another site; About: Licences and notices | 2 settings match "third party". | Other words: the page says "a site shown inside another site" (EF4). The licences are found by the same two words |
| 4 | `https` | Privacy and protection: Pages without encryption | 1 setting matches "https". | Another word for "encryption" |
| 5 | `ip` | General: Proxy (changed with the proxy, #588); Privacy and protection: Keep the blocking lists up to date; Search: Show suggestions from Brave Search as you type; About: Check now; About: Check for updates automatically | 5 settings match "ip". | Another word for "the internet address", and a word of what suggestions send |
| 6 | `brave` | Search: Search engine; Search: Show suggestions from Brave Search as you type | 2 settings match "brave". | The engine's name stands in the names and sentences where the engine is meant |
| 7 | `8 weeks` | Privacy and protection: Take back an allowance that has not been used for | 1 setting matches "8 weeks". | Two words, both found in one setting, in any order |
| 8 | `weeks 8` | Privacy and protection: Take back an allowance that has not been used for | 1 setting matches "weeks 8". | The same, the other way round |
| 9 | `ctrl l` | Keyboard: Commands and their keys | 1 setting matches "ctrl l". | The keys of a command (EK1) |
| 10 | `example.org` | Privacy and protection: Sites to keep; Privacy and protection: Your answers to sites | 2 settings match "example.org". | A site in a list (EF3): it is on the list of sites to keep, and one of its hosts has an answer |
| 11 | `meet` | Privacy and protection: Your answers to sites | 1 setting matches "meet". | The beginning of a host in the list of answers |
| 12 | `shortcut` | Keyboard: Commands and their keys | 1 setting matches "shortcut". | Another word for "keys" |
| 13 | `reset` | nothing | No setting matches "reset". (the button "Put all settings back" is shown under the line) | The button at the end of General is not a setting and is not among the results; it is shown under the line (EF8) |
| 14 | `cook` | Privacy and protection: Protection mode; Privacy and protection: Cookies of a site shown inside another site; Privacy and protection: Cookies and site data on close; Privacy and protection: Sites to keep; Privacy and protection: Clear browsing data | 5 settings match "cook". | The beginning of a word is enough |
| 15 | `sent` | General: Show how much was blocked; Privacy and protection: Cookies of a site shown inside another site; Privacy and protection: Your place; Search: Search engine; Search: Show suggestions from Brave Search as you type; About: Report a problem | 6 settings match "sent". | A word of several sentences: the results stand in the order of the page |
| 16 | `administrator` | About: Check for updates automatically | 1 setting matches "administrator". | A setting that the file fixes (EA6) |
| 17 | `administrator` | nothing | No setting matches "administrator". | Nothing is fixed in this copy |
| 18 | `language` | nothing | No setting matches "language". This browser is in English only for now, so it has no language setting. | No setting, and a sentence that says why (EF7) |
| 19 | `telemetry` | nothing | No setting matches "telemetry". This browser has no telemetry, so there is no setting for it. | The same |
| 20 | `crash` | General: When the browser starts, open | 1 setting matches "crash". A crash report is sent only if you say yes after a crash, each time; there is no setting for it. | The sentence comes with the one setting whose words hold "crash" |
| 21 | `protected video` | nothing | No setting matches "protected video". This browser cannot play protected video yet. | The same; the switch of phase 4 is in no build yet (EF10) |
| 22 | `donate` | nothing | No setting matches "donate". | Nothing, and no sentence: the browser does not mention donations |
| 23 | `xyzzy` | nothing | No setting matches "xyzzy". | Nothing |

### 6.4 Other words

| Setting | Is also found by |
| --- | --- |
| When the browser starts, open | startup, start-up, launch, session, restore, reopen, homepage, home |
| Default browser | links |
| Save downloaded files in | directory, location, save, where |
| Show how much was blocked | count, counter, statistics, hide |
| Protection mode | strict, level, tracking protection |
| Cookies of a site shown inside another site | third-party, third party, tracking, iframe, cross-site |
| Cookies and site data on close | signed out, sign out, log out, logout, exit, quit, clear, delete |
| Pages without encryption | https, http, ssl, tls, secure, insecure, padlock |
| Sites to keep | exceptions, stay signed in, whitelist, allow list |
| Block ads and trackers | adblock, ad blocker, advertising, adverts, shields, blocker |
| Sites where blocking is off | exceptions, whitelist, allow list |
| Keep the blocking lists up to date | ip, filter lists, filters, update, refresh |
| Clear browsing data | delete, erase, wipe, cache, browsing data, forget |
| Use your location | gps, position, geolocation, where i am, permission, permissions, allow |
| Your place | location, gps, position, geolocation, where i am, coordinates, latitude, longitude, town, city |
| Where your location comes from | location, gps, position, geolocation, where i am, place, system, windows, geoclue, source |
| Use your camera | webcam, video, permission, permissions, allow |
| Use your microphone | mic, audio, sound, permission, permissions, allow |
| Show notifications | push, alerts, permission, permissions, allow |
| Read your clipboard | paste, copy, permission, permissions, allow |
| Take back an allowance that has not been used for | expire, revoke, unused, permission |
| Your answers to sites | permission, permissions, allowed, blocked, revoke |
| Search engine | default search, provider, web search |
| Show suggestions from Brave Search as you type | autocomplete, predictions, keystrokes |
| Colours | theme, dark mode, night, color, colors, scheme |
| Text size of the browser's own windows | font, bigger, larger, scale |
| Show the bookmarks bar | favourites, favorites, toolbar |
| Commands and their keys | shortcut, shortcuts, hotkey, hotkeys, keybinding, key bindings |
| Motion | animation, animations, moving |
| Stronger focus outline | ring, highlight, indicator |
| Contrast | high-contrast, colors |
| Ask websites for less motion | motion, animation, animations, reduced motion, moving |
| Zoom for web pages | magnify, enlarge, bigger, larger, size |
| Version {version} | release, build, number |
| Check now | update, upgrade, ip |
| Check for updates automatically | ip, upgrade, auto-update, autoupdate, security fixes |
| What is new in this version | changes, changelog, release notes, news |
| Terms of use | legal, conditions, agreement, eula |
| Privacy notice | legal, policy, data protection |
| Licences and notices | license, licenses, open source, credits, third party, copyright |
| Report a problem | bug, feedback, broken, help, support |

**EF13. The other words of the Network group** (changed with the proxy, #539): "proxy", "socks", "socks5", "tor", "vpn", "network", "connection", "ip" and "firewall".

### 6.5 No setting

| Typed | The sentence | True because |
| --- | --- | --- |
| language, languages, translate, translation, locale, english | This browser is in English only for now, so it has no language setting. | Decision 7 of the UX direction: English only for the first release |
| telemetry, analytics, usage data, data collection, diagnostic | This browser has no telemetry, so there is no setting for it. | The roadmap's privacy commitments: "No telemetry by default"; and no specification describes any |
| account, sync, synchronise, synchronize, sign in to the browser, profile sync | This browser has no account and no sync. | Section 5.9 of the UX direction: there is no account category |
| crash, crashes, crash report | A crash report is sent only if you say yes after a crash, each time; there is no setting for it. | Section 5.12 of the UX direction, and issue #177: asked at the time of a crash, never in advance |
| vertical, sidebar, side panel, tab position, tabs on the side | Tabs are along the top; there is no setting for where they are. | Decision 1 of the UX direction: tabs along the top, and only there |
| extension, extensions, add-on, addon, addons, plugin, plugins | This browser has no extensions yet. | The roadmap: extensions come in phase 4 |
| password, passwords, autofill, passkey | This browser has no password manager yet. | The roadmap: no built-in manager at first |
| protected video, drm, widevine, playready | This browser cannot play protected video yet. | Section 5.14 of the UX direction: its sentence, word for word |

Each sentence is a claim about the browser, and is shipped only while it is true: the one about protected video goes with phase 4, the one about extensions likewise, and the one about crash reports is held against the specification of #177 when there is one.

### 6.6 A search, drawn

```text
+----------------------------------------------------------------------------+
| 4 settings match "ip".                                                     |
|                                                                            |
| Privacy and protection                                                     |
|  Blocking                                                                  |
|   Keep the blocking lists up to date                               [ Off ] |
|       About once a day, this browser asks its makers' server for newer     |
|       lists of ads and trackers to block. The request is the same from     |
|       every copy of this browser and says nothing about you. The server    |
|       sees the internet address it comes from, as every server does.       |
|       Lists from 2 March 2027                                              |
|       The lists are not being updated. Ads and trackers that are newer     |
|       than 2 March 2027 may not be blocked.                                |
|                                                                            |
| Search                                                                     |
|  Search engine                                                             |
|   Show suggestions from Brave Search as you type                   [ Off ] |
|       Each letter you type in the address field is sent to Brave Search    |
|       as you type it, before you press Enter.                              |
|       What is sent                                                         |
|         Sent to Brave Search: the text in the address field, each time it  |
|         changes while you type. As with any connection, Brave Search also  |
|         sees your IP address and the name and version of this browser.     |
|         Not sent: cookies, or anything else that identifies you or this    |
|         copy of the browser; the page you are on; your history, bookmarks  |
|         or open tabs; anything you type in a private window; text that     |
|         looks like an address or the path of a file, from its first dot,   |
|         slash or colon on; text with an @ sign in it; text you paste,      |
|         until you type after it.                                           |
|                                                                            |
| About                                                                      |
|  This version                                                              |
|   [ Check now ]                                                            |
|   Check for updates automatically                                  [ Off ] |
|       About once a day, this browser asks its makers' server whether there |
|       is a newer version, and downloads it if there is. The question is    |
|       the same from every copy of this browser and says nothing about you. |
|       A download shows only which kind of computer it is for. The server   |
|       sees the internet address it comes from, as every server does.       |
|       Automatic checks are off. This browser learns of security fixes only |
|       when you press "Check now".                                          |
+----------------------------------------------------------------------------+
```

The switch for suggestions is found by "IP", a word of what "What is sent" folds away, so its two paragraphs are shown open (EF5).

## 7. Putting everything back

### 7.1 The rules

**ER1. Each setting can be put back by itself** ([EE9](#41-the-rules)). This section is about all of them at once.

**ER2. One button, at the end of General:** "Put all settings back". It is shown under General only, is no eighth category, and stands in a quiet place where the design of the main window has nothing (a difference from that design). What it says afterwards, and "Undo", stay at the end of the page whichever category is shown. General is the category that Settings opens on (EL3), so a person who looks for it sees it at the end of the first page.

**ER3. It gives every setting its usual value, with three exceptions, and changes nothing else.** For the three settings of the mode the usual value is that of the mode that is on. Every command gets its own keys again. The exceptions are the settings of the box (ER6), a check that is off by default ([EU6](#91-the-rules); changed with own requests, #233: this used to say "the two checks in a profile that is older than they are") and what the file fixes ([EA7](#81-the-rules)); the question says each of them when it applies. The mode, the three lists and the list of sites that do not use the proxy stay as they are (ER7 and the paragraph below; changed with the proxy, #539). [Section 7.4](#74-what-it-does-with-each-thing) says for each thing of the page what happens to it.

**The proxy is left alone** (changed with the proxy, #539): `network.proxy`, `network.proxy_server` and `network.proxy_bypass` stay as they are, because putting back a setting that someone made to hide their internet address would show it again. While the choice is not "No proxy", the question says "Your proxy settings are not changed."

**ER4. It asks first, and the question lists every change.** One row for each setting that will change, with its value now and its value afterwards, and one row for the keys. A person sees what they are about to lose, and can cancel because of one row. Focus starts on "Cancel". Checking for a slip and offering "a confirmation option before they commit to the action" is one of the oldest rules of usable design.[4]

**ER5. A row that sets something going says so under itself.**

| When a setting goes back to | The row adds |
| --- | --- |
| Deleting cookies and site data at close | "Cookies and site data will again be deleted when you close the browser, and you will be signed out of every site that is not on "Sites to keep"." |
| Checking for updates | "This browser will again ask its makers' server about once a day whether there is a newer version." |
| Keeping the lists up to date | "This browser will again ask its makers' server about once a day for newer blocking lists." |
| The usual search engine | "What you search for will be sent to Brave Search." |

(Changed with own requests, #233.) The two rows about the checks apply only in a profile of a release that has the check on by default. Where a check is off by default it does not go back to on, and there is nothing to warn of (EU6).

Putting back sends nothing at that moment ([rule UO6 of own requests](../own-requests.md#91-the-rules)), reloads no page and deletes nothing at that moment (EE5).

**ER6. Text size and the settings under Accessibility are left alone unless the person asks.** When one of them has been changed, the question has a box, not ticked: "Also put back the text size and the settings under Accessibility". A person who needs large text or high contrast, and who puts everything back because something else went wrong, must not be left with a page they cannot read, and with an "Undo" they cannot find. Chrome leaves such settings out of its reset: "some settings like fonts or accessibility won't be deleted".[5] Firefox removes them and warns: "If you've made accessibility customizations to Firefox, you may need to add them back after refreshing."[6]

**ER7. What it does not touch, said in the question, always:** "Not touched: your protection mode (Privacy first), history, bookmarks, downloads, passwords, cookies and what sites have stored, your answers to sites, and the lists "Sites to keep", "Sites where blocking is off", "Sites where embedded sites are allowed" and "Sites that may open new tabs"." The mode is the one thing the person chose before anything else, and has no usual value to go back to ([rule FM2 of the first-run screen](../first-run.md#62-the-rules)). The four lists are the person's records, by the line that [rule FC10 of the first-run screen](../first-run.md#81-the-rules) draws; emptying the sites to keep would sign the person out of those sites at the next close. Each list has its own "Remove all" (EP5). The browser has no password manager at first, by the roadmap; "passwords" stands in the sentence for whatever the browser remembers of sign-ins ([rule FC10](../first-run.md#81-the-rules)), so that the sentence need not change when there is more. The record of the first-run screen, the system's choice of default browser and what the file fixes are not touched either; of the last the question says so when the file fixes something. When no setting carries the mark and no command has other keys, there is no question, and the page says "Nothing to put back: no setting has been changed."

**ER8. "Undo".** Afterwards the line "The settings were put back." stands beside the button, with "Undo". It gives back every value exactly as it was, and stays until another setting is changed or the tab is closed. Supporting undo is on the same list of rules,[4] and it is the "reversible" of the W3C's criterion for changes to a person's data.[1] When the question listed nothing and the box was left as it was, the answer changes nothing: the line is "Nothing was put back.", and no "Undo" comes with it; one that was there from before stays.

**ER9. It is not a new start.** Putting everything back does not show the first-run screen or the welcome page again, does not empty the profile, and does not ask the mode again.

### 7.2 The question

A made-up profile: Privacy first, with deleting at close turned off by hand, another search engine, the check for updates turned on, dark colours, pages at 150%, and two commands with other keys. (Changed with own requests, #233: the profile used to have the check for updates turned off, and the question had a row for it. The check stays as the person set it, and the last line of the question says so; EU6.)

```text
+----------------------------------------------------------------------------+
| Put all settings back?                                                     |
| These settings will change:                                                |
|   Cookies and site data on close: "Kept" becomes                           |
|   "Deleted, except for sites you choose to keep".                          |
|       Cookies and site data will again be deleted when you close the       |
|       browser, and you will be signed out of every site that is not        |
|       on "Sites to keep".                                                  |
|   Search engine: "Example Search" becomes "Brave Search".                  |
|       What you search for will be sent to Brave Search.                    |
|   Colours: "Dark" becomes "The same as the system".                        |
|   Keyboard: 2 commands get their own keys back.                            |
| [ ] Also put back the text size and the settings under Accessibility       |
| Not touched: your protection mode (Privacy first), history, bookmarks,     |
| downloads, passwords, cookies and what sites have stored, your answers to  |
| sites, and the lists "Sites to keep", "Sites where blocking is off",       |
| "Sites where embedded sites are allowed" and "Sites that may open new      |
| tabs".                                                                     |
| The two checks under About and under Privacy and protection stay as you    |
| set them.                                                                  |
|                                              [ Cancel ]   [ Put all back ] |
+----------------------------------------------------------------------------+
```

### 7.3 Putting back, worked

| # | The profile | Asks | The question lists | And warns | The box | Afterwards |
| --- | --- | --- | --- | --- | --- | --- |
| 1 | Nothing has been changed | no: "Nothing to put back: no setting has been changed." | nothing | nothing | not shown | No setting carries the mark. The mode is User-friendly |
| 2 | User-friendly; the search engine is Example Search, colours are dark | yes | Search engine: "Example Search" becomes "Brave Search". Colours: "Dark" becomes "The same as the system". | What you search for will be sent to Brave Search. | not shown | No setting carries the mark. The mode is User-friendly |
| 3 | Privacy first, with deleting at close turned off by hand | yes | Cookies and site data on close: "Kept" becomes "Deleted, except for sites you choose to keep". | Cookies and site data will again be deleted when you close the browser, and you will be signed out of every site that is not on "Sites to keep". | not shown | No setting carries the mark. The mode is Privacy first |
| 4 | A profile of a release that has both checks on by default; both were turned off | yes | Keep the blocking lists up to date: "Off" becomes "On". Check for updates automatically: "Off" becomes "On". | This browser will again ask its makers' server about once a day for newer blocking lists. This browser will again ask its makers' server about once a day whether there is a newer version. | not shown | No setting carries the mark. The mode is User-friendly |
| 5 | Zoom at 150%, a stronger focus outline, dark colours; the box is not ticked | yes | Colours: "Dark" becomes "The same as the system". | nothing | shown, not ticked | Still changed: `accessibility.strong_focus`, `accessibility.zoom`. The mode is User-friendly |
| 6 | The same, with the box ticked | yes | Colours: "Dark" becomes "The same as the system". Stronger focus outline: "On" becomes "Off". Zoom for web pages: "150%" becomes "100%". | nothing | ticked | No setting carries the mark. The mode is User-friendly |
| 7 | Only the text size was changed, to 150%; the box is not ticked | yes | nothing | nothing | shown, not ticked | Still changed: `appearance.text_size`. The mode is User-friendly |
| 8 | A profile of such a release; the file fixes updates to off, and the person turned the lists' switch off | yes | Keep the blocking lists up to date: "Off" becomes "On". | This browser will again ask its makers' server about once a day for newer blocking lists. | not shown | No setting carries the mark. The mode is User-friendly |
| 9 | A profile that is older than the checks; the person turned updates on, and chose dark colours | yes | Colours: "Dark" becomes "The same as the system". | nothing | not shown | Still changed: `updates.automatic`. The mode is User-friendly |
| 10 | Two commands have other keys | yes | Keyboard: 2 commands get their own keys back. | nothing | not shown | No setting carries the mark. The mode is User-friendly |
| 11 | Three sites to keep, two sites where blocking is off, two answers; nothing else | no: "Nothing to put back: no setting has been changed." | nothing | nothing | not shown | No setting carries the mark. The mode is User-friendly; the lists are as they were |
| 12 | A profile that is older than the checks; the person turned updates on, and nothing else | yes | nothing | nothing | not shown | Still changed: `updates.automatic`. The mode is User-friendly |
| 13 | A new profile of a release made today; the person turned both checks on, and chose dark colours | yes | Colours: "Dark" becomes "The same as the system". | nothing | not shown | Still changed: `blocking.update_lists`, `updates.automatic`. The mode is User-friendly |
| 14 | The same; the person turned updates on, and nothing else | yes | nothing | nothing | not shown | Still changed: `updates.automatic`. The mode is User-friendly |

Rows 7, 12 and 14 are the cases in which the question has no rows: only a setting of the box was changed, or only a check that is off by default. It then says "No other setting has been changed." in the place of the rows, and its answer changes nothing unless the box is ticked (ER8). Rows 9, 13 and 14 are [EU6](#91-the-rules). Rows 4 and 8 are a profile of a release that has both checks on by default, which no release has until a qualified lawyer's written answer exists (changed with own requests, #233: rows 4 and 8 used to be any new profile, and rows 13 and 14 are new). Beyond these rows the model puts back 51,840 profiles, made of the two modes, every pair out of eighteen sets of changes (one of them empty), five kinds of profile (made today; made by a release with both checks on by default, with updates alone, or with the lists alone; and older than the checks), four states of the file, the box ticked and not, and other keys or none. It fails if the mode or a list changed, if a setting that was to go back did not, if one that was to be left alone moved, if a warning of ER5 is missing or shown for nothing, if a check is on that is off by default and that its person did not turn on, if the sentence of EU6 is missing, is shown for nothing or names the wrong check, or if "Undo" gives back anything but what was there.

### 7.4 What it does with each thing

| Thing | "Put all settings back" |
| --- | --- |
| `startup.open` | Put back to its usual value |
| default browser | Nothing to put back |
| `downloads.folder` | Put back to its usual value |
| `downloads.ask` | Put back to its usual value |
| `new_tab.blocked_count` | Put back to its usual value |
| `new_tab.sites` | Put back to its usual value |
| `new_tab.sites_often` | Put back to its usual value |
| `new_tab.search` | Put back to its usual value |
| `new_tab.cards` | Put back to its usual value |
| `new_tab.background` | Put back to its usual value |
| `pages.separate_processes` | Put back to its usual value |
| `scrolling.middle_button` | Put back to its usual value |
| `network.proxy` | Left alone (changed with the proxy, #539) |
| `network.proxy_server` | Left alone (changed with the proxy, #539) |
| `network.proxy_bypass` | Left alone (changed with the proxy, #539) |
| `protection.mode` | Left alone: the mode stays what it is |
| `cookies.third_party` | Put back to the value of the mode that is on |
| `site_data.clear_on_close` | Put back to the value of the mode that is on |
| `connections.https_only` | Put back to the value of the mode that is on |
| `site_data.keep_for_sites` | Left alone |
| `blocking.enabled` | Put back to its usual value |
| `blocking.off_for_sites` | Left alone |
| `blocking.update_lists` | Left alone where it is off by default, as it is in every profile made today (EU6), and where the file fixes it (EA7); put back to on where it is on by default |
| clear data | Nothing to put back |
| `permissions.location` | Put back to its usual value |
| `location.place` | Put back to its usual value, which is none |
| `location.source` | Put back to its usual value, `place`; the question says, if it was `system`, that sites allowed under it will be asked again (rule LO5 of the research on the location) |
| `permissions.camera` | Put back to its usual value |
| `permissions.microphone` | Put back to its usual value |
| `permissions.notifications` | Put back to its usual value |
| `permissions.clipboard_read` | Put back to its usual value |
| `permissions.take_back_after_weeks` | Put back to its usual value |
| the answers | Left alone |
| `search.engine` | Put back to its usual value |
| `search.suggestions` | Put back to its usual value |
| `appearance.palette` | Put back to its usual value |
| `appearance.theme` | Put back to its usual value |
| `appearance.text_size` | Left alone, unless the box is ticked; then put back to its usual value |
| `appearance.bookmarks_bar` | Put back to its usual value |
| `appearance.graphics_card` | Put back to its usual value |
| `keys.changed` | Put back to its usual value |
| `accessibility.motion` | Left alone, unless the box is ticked; then put back to its usual value |
| `accessibility.motion_pages` | Left alone, unless the box is ticked; then put back to its usual value |
| `accessibility.strong_focus` | Left alone, unless the box is ticked; then put back to its usual value |
| `accessibility.contrast` | Left alone, unless the box is ticked; then put back to its usual value |
| `accessibility.zoom` | Left alone, unless the box is ticked; then put back to its usual value |
| the version | Nothing to put back |
| check now | Nothing to put back |
| `updates.automatic` | Left alone where it is off by default, as it is in every profile made today (EU6), and where the file fixes it (EA7); put back to on where it is on by default |
| what is new | Nothing to put back |
| the terms | Nothing to put back |
| the privacy notice | Nothing to put back |
| licences | Nothing to put back |
| report a problem | Nothing to put back |

### 7.5 Beside the other browsers

Chrome's help lists what its reset changes, and it reaches further than settings: among other things "Content settings: Like letting a site show you pop-ups or use your microphone." and "Cookies and site data: Like items in an online shopping cart."[5] Firefox's "Refresh" keeps bookmarks, history, passwords and cookies and, under the heading "These items and settings will be removed", takes away website permissions and modified preferences.[6] Both therefore remove what this document calls the person's records about sites. This document does not, and says in the question which things those are (ER7); that is a judgement, and its cost is that "everything" means every setting and not every list.

## 8. One file for every account

The specification of own requests asks for "a way for an administrator to set both switches for every account on a computer". A school, a company or a family computer has one person who installs and several who use; that person may bring updates in another way and want the browser to ask its makers nothing, or may want updates to stay on. This document reads "set" as "fix". A starting value that each person could change again would add nothing: "off" is what a new profile has already, and "on" would choose for the person what the welcome page asks them ([rule UO7 of own requests](../own-requests.md#91-the-rules)). Today the file can therefore only keep a check off; it can hold one on where the release that made the profile has it on by default (EA9). (Changed with own requests, #233: the reason given here used to be that both switches are on already in a new profile.)

### 8.1 The rules

**EA1. One file beside the program, with at most two entries.** The file is `fixed-settings.json`, in the folder the browser is installed in, where `TERMS.txt` and `PRIVACY.txt` are ([rule FN7 of the first-run screen](../first-run.md#52-the-rules)). It holds one object whose names are the names of settings and whose values are `"on"` or `"off"`. Two names are read, `updates.automatic` and `blocking.update_lists`, and no others: nobody has asked for more, and a file that could fix any setting would be a second settings page that no person sees. Whoever can write into that folder can write the file; on a computer with several accounts that is its administrator. Firefox has such a file for administrators, "a JSON file called policies.json" in a folder "where the EXE is located",[7] with entries of this kind: "Enable or disable automatic application update." and "Turn off application updates."[8]

**EA2. It is read when the browser starts, and nothing else is done with it.** It is not fetched from anywhere, not written by the browser, and not sent to anyone; there is no managing from afar. An entry with another name or another value is not used, and About says so under the version, once for each such entry, so that the person who wrote the file sees the slip: "An entry of the file fixed-settings.json is not used: {name}." A file that is not in this form is not used at all, and About says "The file fixed-settings.json could not be read and is not used."

**EA3. What it fixes holds for every profile that this copy opens,** whatever the profile says. The profile's own value is kept, and is in force again when the entry or the file is gone. For one of the two values there is an exception: EA9. (Changed with own requests, #233: this used to say that one kind of profile is the exception.)

**EA4. A fixed switch says so and stays in reach.** It shows the fixed state, takes focus, and does not turn; pressing it says the line that is also under it: "Fixed in the file fixed-settings.json beside the program. It cannot be changed here." The line names the file and not a person, so that it is true also of a copy in the person's own folder. It does not say "for every account", since an entry "on" is not in force in a profile in which the check is off by default (EA9; changed with own requests, #233: this used to speak of a profile that is older than the checks). The switch's note stays, since what it says is still true, and so does the line for "off" under the lists' switch. Under the switch for updates the line for "off" speaks of "Check now", which is not there (EA5); its place is taken by "This copy does not check for updates." Firefox's templates have a mark for the same purpose: "Locked: if true, the user cannot change the setting."[8]

**EA5. Where the file fixes updates to off, there is no "Check now".** Whoever fixes updates to off has taken over the updating of this copy, which is the case of [rule UO8 of own requests](../own-requests.md#91-the-rules), a copy that someone else updates; a "Check now" that fetched a package there would work against them. With both switches fixed to off, the copy makes no own request at all, and the person cannot set one off. This reads rule UO8 more widely than it is written, and [rule UW6](../own-requests.md#71-the-rules) says that only a packaged copy lacks the button; a line there is [follow-up 5](#17-proposed-follow-ups). In a copy that someone else updates, an entry for `updates.automatic` is not used, since that copy has no such setting.

**EA6. The search finds a fixed setting** by the words of its line, and by "administrator", "managed", "locked" and "policy" (EF10). Chrome tells a person in its menu that a browser is managed, and says what that can mean: an administrator "can set up or restrict certain features, install extensions, monitor activity, and control how you use Chrome".[9] This file can do one thing, and the page says which.

**EA7. Putting everything back leaves fixed settings as they are,** and the question says so ([ER7](#71-the-rules)).

**EA8. The file cannot do what the page cannot.** It turns the same two switches that a person can turn, to the same two values. One thing follows that a person cannot bring about: where it fixes updates to off, "Check now" goes (EA5). It cannot turn on anything that has no switch, change what a request holds, name another host, or hide the note.

**EA9. Where a check is off by default, the file can turn it off and cannot turn it on.** (Changed with own requests, #233: this rule used to speak of a profile that is older than the checks alone.) A check is off by default in every profile made today ([rule UO2 of own requests](../own-requests.md#91-the-rules)), and in a profile that is older than the checks (EU2). Its person is asked about it once, with nothing chosen for them ([its rule UO7](../own-requests.md#91-the-rules), and [section 9](#9-a-profile-that-is-older-than-the-checks) here), and an entry "on" would choose. For the older profile there is a further reason: [rule UN3 of own requests](../own-requests.md#112-the-rules) has both switches off in such a profile "until its person has been asked", and [EN5](#111-the-rules) lets no new version send more from a profile that exists. So, wherever a check is off by default, an entry "off" is in force as everywhere, and an entry "on" is not: the switch stays an ordinary one, off until its person turns it on, and nothing says that it is fixed. About does not report such an entry as not used (EA2): nothing is wrong with the file. Whether an administrator's file may turn a check on for a person who has not turned it on themselves is a question for the lawyer ([section 16](#16-for-the-owner-and-for-the-lawyer), question 1); until it is answered, the answer here is no. The cost is that, until then, an administrator cannot turn updates on for anybody, and can only ask the people who use the computer to do it (changed with own requests, #233: this sentence used to speak of people who used the browser before it had the checks). In a profile of a release that has a check on by default, the file's "on" is in force for that check.

### 8.2 The file, worked

O1, O2 and O3 are the three requests of [section 3.2 of own requests](../own-requests.md#32-the-three-own-requests): for the index, the lists file and the package. The last two columns were worked out by that specification's model, for a copy whose lists and version are both older than the newest.

| # | The file holds | Fixed | Not used | About shows | The switch for the lists | One check by itself asks for | "Check now" asks for |
| --- | --- | --- | --- | --- | --- | --- | --- |
| 1 | No file | nothing | nothing | the switch, off and "Check now" | the switch, off | no request | O1, O3 |
| 2 | `{"updates.automatic": "on"}` | `updates.automatic`: on, not in force (EA9) | nothing | the switch, off and "Check now" | the switch, off | no request | O1, O3 |
| 3 | `{"updates.automatic": "off"}` | `updates.automatic`: off | nothing | the switch, off, fixed and the line "This copy does not check for updates." in the place of the line for "off" | the switch, off | no request | there is no such button |
| 4 | `{"blocking.update_lists": "off"}` | `blocking.update_lists`: off | nothing | the switch, off and "Check now" | the switch, off, fixed | no request | O1, O3 |
| 5 | `{"updates.automatic": "off", "blocking.update_lists": "off"}` | `updates.automatic`: off, `blocking.update_lists`: off | nothing | the switch, off, fixed and the line "This copy does not check for updates." in the place of the line for "off" | the switch, off, fixed | no request | there is no such button |
| 6 | `{"updates.automatic": "never", "search.suggestions": "on"}` | nothing | updates.automatic, search.suggestions | the switch, off and "Check now"; the line "An entry of the file fixed-settings.json is not used: updates.automatic."; the line "An entry of the file fixed-settings.json is not used: search.suggestions." | the switch, off | no request | O1, O3 |
| 7 | `updates = off` | nothing | the whole file | the switch, off and "Check now"; the line "The file fixed-settings.json could not be read and is not used." | the switch, off | no request | O1, O3 |
| 8 | `{"updates.automatic": "on"}`, in a copy that someone else updates | nothing | updates.automatic | "Updates for this copy come from where you installed it."; the line "An entry of the file fixed-settings.json is not used: updates.automatic." | the switch, off | no request | there is no such button |
| 9 | `{"updates.automatic": "on"}`, in a profile of a release that has both checks on by default; the person had turned updates off | `updates.automatic`: on | nothing | the switch, on, fixed and "Check now" | the switch, on | O1, O2, O3 | O1, O2, O3 |

Row 5 is the copy that asks its makers nothing. Row 6 has a value that is no value and a name that is not one of the two. Row 8 is the last sentence of EA5. In row 2 the file says "on" for a check that is off by default, and the entry is not in force (EA9). Row 9 is the same file in a profile of a release that has both checks on by default, where it is (changed with own requests, #233: row 2 used to be in force, row 9 is new, and rows 1, 3, 4 and 6 to 8 show a profile made today, with both checks off unless the person turns them on). Rows 3 and 5 show the line that takes the place of the line for "off" (EA4), and rows 6 to 8 the lines of EA2.

### 8.3 What is not specified

Windows has other ways to set a thing for every account, the registry and Group Policy among them; Firefox's help says of its file that it "will not work if Firefox is already being managed using Group Policy".[7] Nothing of the kind is specified here. An option of the installer that writes the file, and what an update does with the file, are for the installer and the updater ([follow-up 11](#17-proposed-follow-ups)).

## 9. A profile that is older than the checks

If a release goes out without the two checks and a later one brings them, [rule UN3 of own requests](../own-requests.md#112-the-rules) says that a profile which exists already has both switches off until its person has been asked, and leaves to this document where and how. The case arises only if the checks are not shipped with the first release that is meant for people, which that specification advises against. (Changed with own requests, #233.) A new profile is now in much the same place: until a qualified lawyer's written answer exists, both switches are off in it until its person turns them on. It is asked on the welcome page ([its rule UO7](../own-requests.md#91-the-rules)), and not in the view of this section, which is for a profile that has no welcome page to come.

### 9.1 The rules

**EU1. Which profiles.** A profile that was made by a version without the checks. The profile keeps the version that made it ([EN4](#111-the-rules)).

**EU2. Both switches are off in it,** and their usual value there is off: nothing turns them on but the person. The file of section 8 can fix one to off there, and cannot turn one on ([EA9](#81-the-rules)). (Changed with own requests, #233: the same holds in every profile for a check that is off by default; [EE4](#41-the-rules).)

**EU3. The person is asked once, in Settings itself.** At the first start of a version with the checks, after step 1 of the first-run screen has been shown again if the changed notice brings it ([its rule FR11](../first-run.md#31-the-rules)), a tab opens with Settings in a view of its own: the heading "Two new settings", the lines "This version can check for updates and for newer blocking lists by itself. Neither is on unless you turn it on. You find both again in Settings, under About and under Privacy and protection.", the two switches with their notes and their lines for "off", exactly as they stand in their categories, and "Done". "Done" leaves the view and shows Settings on General; the tab stays. If the browser was started with an address, the tab opens behind that page, as the welcome page does ([rule FH3 of the first-run screen](../first-run.md#9-from-the-screen-to-the-welcome-page)).

**EU4. Neither is turned on for the person, and neither is praised.** Both switches are off, are drawn like every other switch, and have no "recommended". The line for "off" under each says what staying off means, in the words of own requests (`updates_off` and `lists_off` in [section 12.2](#122-words-taken-from-the-other-specifications)). A person who wants a check turns its switch on, and nothing is sent at that moment ([rule UO6](../own-requests.md#91-the-rules)). This is how [rule UO7 of own requests](../own-requests.md#91-the-rules) offers the checks on the welcome page, "with neither chosen" (changed with own requests, #233: this used to say "would offer").

**EU5. Once.** "Done", or closing the tab, ends it. The view is not shown again, at this start or a later one, whatever the switches were left at. There is no dot, no reminder and no second question ([rule UO5](../own-requests.md#91-the-rules)). The profile notes that the person has been asked.

**EU6. Putting everything back does not turn them on.** In such a profile "Put all settings back" leaves the two switches as the person set them, and the question says "The two checks under About and under Privacy and protection stay as you set them." A person who turned a check on there does not carry the mark for nothing: the mark "Changed by you" is true of it, and "Put back" would turn it off. (Changed with own requests, #233.) The same holds in every profile for a check that is off by default, which today is both checks in every profile: putting everything back neither turns such a check on nor turns off one that its person turned on. The sentence counts a check that is off by default, that this copy shows, and that the file does not fix. Where that holds of one of the two alone, the sentence names that one (`reset_check_updates` and `reset_check_lists` in [section 12.1](#121-the-words-of-this-document)); where it holds of neither, nothing is said. Of a check that the file fixes the question says what it says of every fixed setting (EA7), and not that it stays as the person set it.

**EU7. Where the file fixes both switches to off, nothing is asked,** since there is nothing to turn on. Where it fixes one to off, the view shows that one as fixed ([EA4](#81-the-rules)) and the other as a switch. An entry "on" changes nothing here ([EA9](#81-the-rules)).

**EU8. It is one more time the browser speaks first.** [Section 5.12 of the UX direction](../ux-direction.md#512-updates-and-attention) lists those times, and this is not among them. It needs a row there ([follow-up 6](#17-proposed-follow-ups)). The reason to speak: asking only where the switches are would leave a person who never opens Settings without updates for good, and without knowing it.

### 9.2 Profiles, worked

| # | The profile | At this start | Updates | The lists | Why |
| --- | --- | --- | --- | --- | --- |
| 1 | A new profile | nothing is shown | off | off | A new profile: each check is as the release has it, and the welcome page asks about one that is off (rules UO2 and UO7 of own requests) |
| 2 | A profile made by a version without the checks; the first start of a version that has them | the view, in a tab in front | off | off | The first start of a version with the checks, in a profile that is older than they are (EU3) |
| 3 | The same, started with an address | the view, in a tab behind the page that was asked for | off | off | The first start of a version with the checks, in a profile that is older than they are (EU3) |
| 4 | The same profile, at a later start; the person closed the view without turning anything on | nothing is shown | off | off | The view was shown once, and is not shown again (EU5) |
| 5 | The same profile; the person turned updates on in the view | nothing is shown | on | off | The view was shown once, and is not shown again (EU5) |
| 6 | An older profile on a computer whose file says "on" for both switches, which is not in force in such a profile (EA9) | the view, in a tab in front | off | off | The first start of a version with the checks, in a profile that is older than they are (EU3) |
| 7 | An older profile; the file fixes updates to off and says nothing of the lists | the view, in a tab in front | off | off | The first start of a version with the checks, in a profile that is older than they are (EU3) |
| 8 | An older profile; the file fixes both switches to off | nothing is shown | off | off | The file fixes both switches to off: there is nothing to turn on (EU7) |

Row 6 is EA9, and rows 7 and 8 are EU7.

Whether showing this view counts as having asked, in the sense that matters to [question 2 of own requests](../own-requests.md#15-for-the-owner-and-for-the-lawyer), is for the lawyer.

## 10. Keyboard, pointer and focus

Screen-reader support does not gate the first release (decision 5 of the UX direction). Use from the keyboard alone does.

### 10.1 Keys

| Key | Where | What it does |
| --- | --- | --- |
| Tab, Shift+Tab | Anywhere on the page | Move focus to the next or the previous stop, in the order of section 10.2. After the last comes the first entry of the Library in the sidebar, and before the first its last one; from there Tab goes back into the page |
| Up, Down | The list of categories | Move to the next or previous category and show it. Nothing is changed by looking (EL3) |
| Up, Down | The two modes | Move to the other mode. It is not chosen (EO4) |
| Space | On a mode | Choose it |
| Space, Enter | On a switch | Turn it |
| Space, Enter, Alt+Down | On a list that opens | Open it. Up and Down then move in it; Enter or Space chooses; Escape closes it with nothing chosen |
| Space, Enter | On a button | Press it |
| Up, Down | In one of the five lists (changed with the proxy, #539) | Move to the next or the previous button of the list (EO3) |
| Space | On a box | Ticks it, or clears it |
| Typing, then Enter | In the field that "Add a site" opens | Enter adds the site |
| Any keys but Escape | In a row that waits for new keys (EK2) | They are taken as the new keys, if EK3 to EK6 allow. While the row waits no key does anything else: not Tab, not Ctrl+F, not F6. The row says how to leave: "Press the new keys, or Escape to cancel." |
| Typing | The search field | Searches as each letter is typed (EF1) |
| Escape | In a question | "Cancel" |
| Escape | In a list that is open, in the field of "Add a site", or in a row that waits for keys | Closes it, with nothing changed |
| Escape | Elsewhere, while there is a search | Clears it (EF9) |
| Ctrl+F | Anywhere on the page | Focus to the search field. A judgement, and #73's to confirm |
| F6 | Anywhere | Between the toolbar and the page, as on every page ([section 8 of the UX direction](../ux-direction.md#8-what-the-minimal-window-of-55-should-already-respect), item 6) |

Where more than one row for Escape applies, the innermost does.

### 10.2 Focus order

| View | Tab goes through, in this order |
| --- | --- |
| Settings, with General shown | the three entries of the Library in the sidebar (they come before the page from the toolbar, and after its last stop); the search field; "Only settings that can send something"; the list of categories (one stop; Up and Down move in it); When the browser starts, open; Default browser; Save downloaded files in; Show how much was blocked; "Put all settings back"; then the first again |
| A question | the box, if the question has one; "Cancel", where focus starts; the answer that acts; then round again, and not out of the question |

**EO1. Everything on the page can be done from the keyboard,** with the keys of section 10.1. Nothing needs a pointer, two keys at once beyond the modifiers, or a key held down.

**EO2. The order of focus is the order of reading:** the Library of the sidebar, the search field, the button beside it, the list of categories as one stop, then the settings of the category from top to bottom, each with its "Put back" after it when it has one, and at the end of General "Put all settings back".

**EO3. The list of categories is one stop, and so is each of the five lists.** (Five with the proxy; changed with the proxy, #539.) Tab enters the list of categories on the category that is shown and leaves it again; Up and Down move in it. A list of sites, of answers or of commands is entered on its first button and left with Tab; Up and Down move between its buttons in the order of reading: "Remove" for each row, then "Add a site" where there is one, then "Remove all"; for the commands, in each row "Change" and "Remove" for each key, then "Add a key", then "Put back" where the row has it, and, while the row says that the keys belong to another command, "Use it here instead" and "Cancel". An empty list is a stop as well, and what is read there is its one line, so that the line is not passed over ([ED3](#13-what-a-screen-reader-is-given)). That a list is one stop is a judgement; whether the list of commands, which is long, should be walked another way is #73's ([follow-up 1](#17-proposed-follow-ups)).

**EO4. Nothing is chosen by moving.** On the first-run screen an arrow key chooses the mode it moves to, which [its section 10.1](../first-run.md#101-keys) calls safe "because a choice counts for nothing until "Start browsing" is pressed". In Settings a choice counts at once, and a switch of the mode can ask a question. So here the arrows move between the two modes without choosing, and Space chooses. The W3C's pattern for such a group knows both ways: ordinarily an arrow will "check the newly focused button", and inside a toolbar "the button that is checked does not change".[3] A list that opens changes nothing until a value is chosen in it. When focus arrives on the modes or on a list that opens, it is on the value in force. Changing a setting never moves a person somewhere else without having said so.[1]

**EO5. Focus is always visible, never under something, and never lost.** When a setting changes under the person's hand (a fixed line appears, a mark appears), focus stays on the control.

**EO6. A question holds the keyboard until it is answered.** It opens with focus on "Cancel"; Tab goes round inside it; Escape is "Cancel". After either answer, focus is on the control that asked. After "Put all back" has put something back, "Undo" is the next stop.

**EO7. A fixed control is a stop like any other** (EA4).

**EO8. Pointer.** Every target is at least 24 by 24 pixels, as [principle 8 of the UX direction](../ux-direction.md#51-principles) asks. A click on a name does what a click on its control does. Nothing acts when the pointer only rests on it.

### 10.3 Runs of keys, worked

Each row begins on a page as the first column says, and the model fails if a run ends anywhere but where its row says.

| # | Starts | Keys | Ends on | Then | Why |
| --- | --- | --- | --- | --- | --- |
| 1 | Settings opened from the menu, Privacy first | Tab, Tab, Down, Tab | Protection mode, on "Privacy first" | mode: Privacy first | The search field, the button beside it, the list of categories, the first setting. Focus lands on the mode that is on (EO4) |
| 2 | On the mode, Privacy first | Up | Protection mode, on "User-friendly" | mode: Privacy first | An arrow moves to the other mode and does not choose it (EO4) |
| 3 | The same | Up, Space | Protection mode, on "User-friendly" | mode: User-friendly; said: "User-friendly is on. Cookies and site data are kept when you close the browser." | Space chooses. To User-friendly nothing is asked when no setting of the mode was changed by hand (EP2) |
| 4 | Opened with "Change mode", User-friendly | Down, Space | "Cancel", in the question | mode: User-friendly | To Privacy first a question comes first, with focus on "Cancel" (EP2, EO6) |
| 5 | The same | Down, Space, Escape | Protection mode, on "User-friendly" | mode: User-friendly | Escape is "Cancel": nothing changed, and focus is back on the mode that is on |
| 6 | The same | Down, Space, Tab, Enter | Protection mode, on "Privacy first" | mode: Privacy first; said: "Privacy first is on. Cookies and site data are deleted when you close the browser, except for the sites to keep." | The answer that switches |
| 7 | Opened from the menu | type `dark`, Tab, Tab, Tab, Space, Down, Down, Enter | Colours, on "Dark" | mode: User-friendly; colours: Dark | A setting is changed where the search shows it (EF5). Space opens the list, the arrows move in it, Enter chooses (EO4) |
| 8 | The same | type `dark`, Tab, Tab, Tab, Escape | the search field | mode: User-friendly | Escape clears the search, and focus goes to the field (EF9) |
| 9 | Nothing has been changed | Enter | "Put all settings back" | mode: User-friendly; said: "Nothing to put back: no setting has been changed." | No question (ER7) |
| 10 | Dark colours and suggestions were chosen | Enter | "Cancel", in the question | mode: User-friendly; colours: Dark | The question, with focus on "Cancel" (ER4) |
| 11 | The same | Enter, Tab, Enter | "Put all settings back" | mode: User-friendly; colours: The same as the system; said: "The settings were put back." | Put back; focus is where the question was asked |
| 12 | The same | Enter, Tab, Enter, Tab, Enter | "Put all settings back" | mode: User-friendly; colours: Dark; said: "Your settings are as they were before." | "Undo" is the next stop, and gives back what was there (ER8) |
| 13 | On "Cookies and site data on close", User-friendly | Space, Down, Enter | "Cancel", in the question | mode: User-friendly | Deleting at close, turned on by hand, asks first as the switch of the mode does (EP4) |
| 14 | The same | Space, Down, Enter, Tab, Enter | Cookies and site data on close, on "Deleted, except for sites you choose to keep" | mode: User-friendly | The answer that turns it on; the setting then carries the mark "Changed by you" |
| 15 | Opened with "Open settings"; the file fixes the lists' switch | Tab, Tab, Space | Keep the blocking lists up to date | mode: User-friendly; said: "Fixed in the file fixed-settings.json beside the program. It cannot be changed here." | A fixed switch takes focus, does not change, and says why (EA4) |
| 16 | Dark colours and suggestions were chosen | Enter, Escape | "Put all settings back" | mode: User-friendly; colours: Dark | Escape in the question is "Cancel": nothing is put back, and there is nothing to undo (EO6) |
| 17 | The same | Enter, Enter | "Put all settings back" | mode: User-friendly; colours: Dark | Enter on "Cancel", where focus starts, does the same |
| 18 | The same | Enter, Tab, Enter, Shift+Tab, Shift+Tab, Space, Tab, Tab, Tab | "Put all settings back" | mode: User-friendly; colours: The same as the system | After the settings were put back, the switch of the new tab page, two stops before with the proxy's choice between (changed with the proxy, #588), is turned: "Undo" is gone, and Tab passes its "Put back" to the button (ER8) |

## 11. Names and storing

The other specifications proposed names "for #79, which owns how settings are named and stored". This section confirms them.

### 11.1 The rules

**EN1. A name is two words with a dot between,** in small letters, with an underscore inside a word where it is needed: the part of the browser, then the thing. The names that the five specifications proposed are taken as they are. A name is never given a new meaning; a setting that changes its meaning gets a new name.

**EN2. One readable file in the profile.** The settings are kept in one text file that a person can open and read, in the profile, which is theirs ([section 4.1 of the UX direction](../ux-direction.md#41-patterns-that-serve-a-business-we-do-not-have): "its data is in files the person owns"). It holds the mode, the values that differ from the usual ones (a choice of the proxy or of the search engine is held even when it is the usual one), and the lists. A new profile has no value of its own (the two defaults of EN4 are written down beside the settings, and are no values of its person; changed with own requests, #233); that is what test T1 of the address field means by "the default settings". The form of the file is for whoever builds it.

**EN3. A change is written when it is made** (EE5), so that a crash loses none.

**EN4. Beside the settings, the profile keeps things that are no settings:** the record of the first-run screen; the times of the last check and of the last tries, the number of the last index and, for each of the two checks, the date its person turned it on ([section 14 of own requests](../own-requests.md#14-settings-this-specification-needs); changed with own requests, #233: the date is new. Settings does not show it: nothing asks for it, and it would be one more line under each switch. While the file holds a check off that its person had turned on, the date stays with the person's own value (EA3). A check that goes back to on because on is its usual value has no date: it is on by default again); the notes of what was taken back ([section 16 of permission prompts](permission-prompts.md#16-settings-this-specification-needs)); the version that made the profile; the default of each of the two checks in the release that made it, written down when the profile is made ([rule UO2 of own requests](../own-requests.md#91-the-rules); changed with own requests, #233); and whether the person has been asked about the two checks (EU1, EU5). None is on the page as a control, none is put back by section 7, and none is sent to anyone.

**EN5. A new version never makes more leave the computer in a profile that exists.** If a later version changes the usual value of a setting so that more would be sent, a profile made before keeps the value it had in force. [Rule FR11 of the first-run screen](../first-run.md#31-the-rules) says that a changed notice never turns a sending on by itself, and rule UN3 of own requests applies it to the checks; this rule says it of every setting. How it is carried out, by the version that made the profile or by writing such values down when a profile is made, is for whoever builds it; test ET10 says what must hold.

**EN6. Nothing of the settings is sent.** There is no account and no sync. The file is not read by pages, and no page can open `about:settings` or put it in a frame ([rule D11 of the address field](address-field.md#32-the-rules)).

### 11.2 The names

| Name | Values | Usual value in User-friendly | In Privacy first | The name comes from |
| --- | --- | --- | --- | --- |
| `startup.open` | `new_tab`, `last_tabs` | `new_tab` | `new_tab` | this document |
| `downloads.folder` | a folder | the system's folder for downloads, for this account | the system's folder for downloads, for this account | this document |
| `downloads.ask` | `on`, `off` | `off` | `off` | this document |
| `new_tab.blocked_count` | `on`, `off` | `on` | `on` | this document |
| `new_tab.sites` | `on`, `off` | `on` | `on` | issue #2661 |
| `new_tab.sites_often` | `on`, `off` | `on` | `on` | issue #2661 |
| `new_tab.search` | `on`, `off` | `on` | `on` | issue #2661 |
| `new_tab.cards` | `on`, `off` | `on` | `on` | issue #2661 |
| `new_tab.background` | `night`, `dusk`, `forest` | `night` | `night` | issue #2661 |
| `scrolling.middle_button` | `on`, `off` | `on` on Windows, else `off` | the same | issue #1227 |
| `network.proxy` | `none`, `system`, `manual` | `none` | `none` | the design of proxy settings |
| `network.proxy_server` | none, or `http://` or `socks5://`, then an optional user name, the server and the port; never a password | none | none | the design of proxy settings |
| `protection.mode` | `user-friendly`, `privacy-first` | none | none | the first-run screen, section 15 |
| `cookies.third_party` | `partitioned`, `blocked` | `partitioned` | `blocked` | the first-run screen, section 15 |
| `site_data.clear_on_close` | `off`, `on` | `off` | `on` | the first-run screen, section 15 |
| `connections.https_only` | `off`, `on` | `off` | `on` | the first-run screen, section 15 |
| `fingerprinting.protection` | `standard`, `strict` | `standard` | `strict` | the first-run screen, section 15 |
| `blocking.enabled` | `on`, `off` | `on` | `on` | the site button, section 13 |
| `blocking.update_lists` | `on`, `off` | `off` | `off` | own requests, section 14 |
| `permissions.location` | `ask`, `block` | `ask` | `ask` | permission prompts, section 16 |
| `location.place` | none, or two numbers as the table of section 5.4 of the research on the location keeps them (`61.498, 23.761`); stored as that text, and not stored while there is none | none | none | the research on the location, section 8 |
| `location.source` | `place`, `system` | `place` | `place` | the research on the location, section 8 |
| `permissions.camera` | `ask`, `block` | `ask` | `ask` | permission prompts, section 16 |
| `permissions.microphone` | `ask`, `block` | `ask` | `ask` | permission prompts, section 16 |
| `permissions.notifications` | `ask`, `block` | `ask` | `ask` | permission prompts, section 16 |
| `permissions.clipboard_read` | `ask`, `block` | `ask` | `ask` | permission prompts, section 16 |
| `permissions.take_back_after_weeks` | `4`, `8`, `26` | `8` | `8` | permission prompts, section 16 |
| protected video | `on`, `off` | `on` | `on` | permission prompts, rule PV4, which gives it neither a name nor values: the row keeps a place for it |
| `search.engine` | an engine of [the list of engines](search-engines.md) | `brave` | `brave` | the address field, section 10 |
| `search.suggestions` | `off`, `on` | `off` | `off` | the address field, section 10 |
| `appearance.palette` | `fjord`, `birch`, `aurora`, `kaamos` | `fjord` | `fjord` | [palette.md](palette.md) |
| `appearance.theme` | `system`, `light`, `dark` | `system` | `system` | this document |
| `appearance.text_size` | `100`, `125`, `150`, `200` | `100` | `100` | this document |
| `appearance.bookmarks_bar` | `new_tab`, `always` | `new_tab` | `new_tab` | this document |
| `accessibility.motion` | `system`, `reduce` | `system` | `system` | this document |
| `accessibility.motion_pages` | `off`, `on` | `off` | `off` | issue #852 |
| `accessibility.strong_focus` | `off`, `on` | `off` | `off` | this document |
| `accessibility.contrast` | `system`, `high` | `system` | `system` | this document |
| `accessibility.zoom` | `50`, `67`, `75`, `80`, `90`, `100`, `110`, `125`, `150`, `175`, `200`, `250`, `300` | `100` | `100` | this document |
| `updates.automatic` | `on`, `off` | `off` | `off` | own requests, section 14 |
| `site_data.keep_for_sites` | a list | empty | empty | the first-run screen, section 15 |
| `blocking.off_for_sites` | a list | empty | empty | the site button, section 13 |
| `network.proxy_bypass` | a list | empty | empty | the design of proxy settings |
| the answers | a list | empty | empty | permission prompts, section 16 |
| `keys.changed` | a list | empty: every command has its own keys | empty: every command has its own keys | this document |

Eleven names are new with this document and three with the proxy (changed with the proxy, #539); the others are the proposals of the five specifications, unchanged. "The answers" has no name of this kind in its specification and gets none here.

## 12. Every word

**EX1. All of it is in the one text module** that [item 14 of section 8 of the UX direction](../ux-direction.md#8-what-the-minimal-window-of-55-should-already-respect) asks for, under the names below. Every drawing of this document was made from these strings.

**EX2. English only** (decision 7), in the spelling of the other specifications.

**EX3. No name.** No string holds the name of a product or of a project; the page says "this browser". One exception, made with the system's location service as a choice (issue #376, rule PX3 of [permission prompts](permission-prompts.md#13-every-word)): the words that say what leaves the computer with `location.source` on Windows (`source_leaves_windows`) name Windows and Microsoft, as what Microsoft says it sends, and that string alone does; the words for Linux name neither. The one name on the page that is not the person's own is the search engine's, which comes from the list of engines.

**EX4. No mention of donations, and no praise.** No string says "recommended", and none calls a choice the best or the safest.

**EX5. Words that another specification fixed are shown as they stand there,** from the same constants in the code. The model takes them from the models of the first-run screen, of own requests and of permission prompts, and looks up the address field's in its document. A word of this document that differs from a proposal made elsewhere is listed in section 18.

### 12.1 The words of this document

The braces mark a place for a value.

A category's sentence (`privacy_says` to `about_says`) names only what the build shows ([EE10](#41-the-rules)): whoever adds a setting to what the page shows (`SHOWN` in the code) looks at the sentence again.

| Name | Text | Where |
| --- | --- | --- |
| `title` | Settings | The tab's title and the page's heading |
| `search_label` | Search settings | The search field: its name, and its words while it is empty |
| `search_one` | 1 setting matches "{text}". | Above the results, and said without moving focus (EF5) |
| `search_many` | {n} settings match "{text}". | The same, for any other number |
| `search_none` | No setting matches "{text}". | In the place of the results when nothing matches (EF6) |
| `filter_leaves` | Only settings that can send something | Button beside the search field (EF11) |
| `filter_says` | Show the settings that can send something from this computer | The description of that button, for a screen reader (EF11) |
| `privacy_says` | What sites may store and see, and what is blocked. | Under the heading of Privacy and protection |
| `general_says` | What the browser does when it starts. | Under the heading of General |
| `search_says` | Which search engine is used, and what is sent to it. | Under the heading of Search |
| `appearance_says` | How the browser's own windows look. | Under the heading of Appearance |
| `keyboard_says` | Which keys carry out which command. | Under the heading of Keyboard |
| `accessibility_says` | What makes web pages easier to see. | Under the heading of Accessibility |
| `about_says` | Which version this is, how it is updated, and on what terms. | Under the heading of About |
| `filter_heading` | Settings that can send something from this computer | Heading of the view that the button opens |
| `cat_general` | General | The list of categories, and the heading of the category |
| `cat_privacy` | Privacy and protection | The same |
| `cat_search` | Search | The same |
| `cat_appearance` | Appearance | The same |
| `cat_keyboard` | Keyboard | The same |
| `cat_accessibility` | Accessibility | The same |
| `cat_about` | About | The same |
| `cat_list` | Categories | The name of the list of categories, for a screen reader (ED1) |
| `on` | On | A switch that is on (EE7) |
| `off` | Off | A switch that is off |
| `changed_mark` | Changed by you | Beside a setting that differs from its usual value (EE9) |
| `put_back` | Put back | Button beside that mark, drawn as an underlined link |
| `put_back_name` | Put back: {name} | The name of that button for a screen reader, with the name of its setting (ED4) |
| `remove_name` | Remove {entry} | The name of a "Remove" button for a screen reader, with the site or the answer of its row (ED4) |
| `cancel` | Cancel | Every question, the answer that changes nothing |
| `remove_all` | Remove all | Under each of the three lists, when it has an entry |
| `as_system` | The same as the system | First value of Colours, Motion and Contrast |
| `fixed_line` | Fixed in the file fixed-settings.json beside the program. It cannot be changed here. | Under a setting that the file fixes (EA4) |
| `fixed_unread` | An entry of the file fixed-settings.json is not used: {name}. | About, under the version, once for each entry of the file that is not used (EA2) |
| `fixed_unread_file` | The file fixed-settings.json could not be read and is not used. | The same place, when the file is not in the form of EA1 |
| `fixed_no_check` | This copy does not check for updates. | Under the switch for updates, in the place of its line for "off", where the file fixes it to off (EA4, EA5) |
| `private_line` | Settings are the same in every window. A change you make here is kept after this private window is closed. | Top of the page, in a private window (EL8) |
| `pages_line` | Pages that are open follow this after they are reloaded. | Under the switch for blocking, after it was changed (EP6) |
| `g_start` | When the browser starts | General, first group |
| `startup_name` | When the browser starts, open | General: the name of `startup.open` |
| `startup_new` | A new tab | Its first value |
| `startup_last` | The tabs of last time | Its second value |
| `startup_says` | Sets what the browser opens when you start it; with the tabs of last time, their pages are loaded again, so those sites are contacted at every start. | Its sentence |
| `startup_note` | After an update or a crash your tabs come back, whichever is chosen. | A second line under it |
| `g_default` | Default browser | General, second group |
| `default_says` | The default browser is the one that opens when you click a link in another program. | The sentence of that group |
| `default_yes` | This is your default browser. | The line, when the system says so |
| `default_no` | This is not your default browser. | The line, when it does not |
| `default_button` | Make this the default browser | Button beside the line `default_no` |
| `default_system` | The system's own settings open, and you choose there. | The button's description, where the system does not let a program make itself the default (EG3) |
| `g_downloads` | Downloads | General, third group |
| `downloads_name` | Save downloaded files in | The name of `downloads.folder`; the folder's path stands beside it |
| `downloads_says` | Files you download are saved in this folder. | Its sentence |
| `downloads_change` | Choose a folder | Button; it opens the system's dialog for choosing a folder |
| `g_newtab` | New tab page | General, fourth group |
| `newtab_name` | Show how much was blocked | The name of `new_tab.blocked_count` |
| `newtab_says` | The new tab page shows one line that counts the requests blocked in the last 7 days, counted on this computer and sent nowhere. | Its sentence |
| `mode_uf_on` | User-friendly is on. Cookies and site data are kept when you close the browser. | Under the two modes, after a switch to User-friendly |
| `mode_pf_on` | Privacy first is on. Cookies and site data are deleted when you close the browser, except for the sites to keep. | The same, after a switch to Privacy first |
| `mode_pages` | Pages that are open follow the new mode fully after they are reloaded. | Under that line, after any switch (EP3) |
| `q_pf_heading` | Switch to Privacy first? | The question before a switch to Privacy first (EP2) |
| `q_close_body` | Nothing is deleted now. When you next close the browser, cookies and site data of every site are deleted, and you are signed out of every site. To stay signed in to a site, add it to "Sites to keep" before you close the browser. | That question, and the question before deleting at close is turned on by hand (EP4) |
| `q_pf_yes` | Switch to Privacy first | That question, the answer that switches |
| `q_uf_heading` | Switch to User-friendly? | The question before a switch to User-friendly while a setting of the mode carries the mark of a change made by hand |
| `q_uf_yes` | Switch to User-friendly | That question, the answer that switches |
| `q_put_back` | These settings, which you changed by hand, will follow the mode again: {settings}. | Both questions, when a setting that was changed by hand will follow the mode again (EP2) |
| `g_sets` | What this mode sets | Privacy and protection, second group |
| `third_says` | Whether an embedded site, like a video, can keep cookies there. | The sentence of `cookies.third_party` |
| `close_says` | Deleting them signs you out of every site except those you choose to keep. | The sentence of `site_data.clear_on_close` |
| `q_close_heading` | Delete cookies and site data at every close? | The question before deleting at close is turned on by hand (EP4) |
| `q_close_yes` | Delete at every close | That question, the answer that turns it on |
| `http_says` | Opens at once, or only after you agree. | The sentence of `connections.https_only` |
| `third_partitioned_drawn` | Kept apart per site | The closed list of `cookies.third_party`; its entry says "Kept apart for each site it is shown in" |
| `https_only_drawn` | Ask first | The closed list of `connections.https_only`; its entry says "Tried with encryption first; opened without it only after you agree" |
| `g_keep` | Sites to keep | Privacy and protection, third group, and the name of the list |
| `keep_says` | Cookies and site data of these sites are kept when the rest is deleted at close; what other sites shown inside them have stored is not. | Its sentence |
| `keep_unused` | This list is used only while cookies and site data are deleted at close. | Under it, while nothing is deleted at close |
| `keep_empty` | No site is on this list. | In the place of the rows, when the list is empty |
| `keep_removed` | {site} will be signed out when you next close the browser, unless you add it again before then. | Said, and shown under the list, after a site was removed from it while cookies and site data are deleted at close (EP5) |
| `add_site` | Add a site | Button under the list |
| `add_field` | Site name, such as example.org | The name of the field that the button opens |
| `add_bad` | "{text}" is not the name of a site. | Under the field, when what was typed is not a site name |
| `q_keep_all_heading` | Remove all {n} sites from "Sites to keep"? | The question before the whole list is emptied |
| `q_keep_all_body` | While cookies and site data are deleted at close, these sites will be signed out when you next close the browser. | That question |
| `blocking_name` | Block ads and trackers | The name of `blocking.enabled` |
| `blocking_says` | On every site, unless you turn it off for one in its site panel. | Its sentence |
| `offsites_name` | Sites where blocking is off | The name of the list `blocking.off_for_sites` |
| `offsites_says` | On these sites nothing is blocked, so their advertising and tracking services are contacted; you turned blocking off for them in the panel of the site button. | Its sentence |
| `offsites_empty` | Blocking is not off for any site. | In the place of the rows, when the list is empty |
| `q_offsites_all_heading` | Remove all {n} sites from "Sites where blocking is off"? | The question before the whole list is emptied |
| `q_offsites_all_body` | Blocking will be on again on these sites. Pages that are open follow this after they are reloaded. | That question |
| `lists_failed` | The lists could not be updated since {date}. | Under the date of the lists, after 14 days in which no check ended with the lists that the index names in use, unless it names older ones (EP7; changed with the blocker's lists, #222) |
| `g_history` | History | Privacy and protection, fifth group |
| `history_keep_name` | Keep a list of the pages I visit | The name of the switch `history.keep` |
| `history_keep_says` | Keeps the pages you visit in a list on this computer, for the history page and the address field; when it is off no page is added, and the list that is there stays until you delete it. | Its sentence |
| `g_clear` | Clear what has been stored | Privacy and protection, sixth group |
| `clear_name` | Clear browsing data | Button |
| `clear_says` | History, cookies, cached files | The sentence beside the button |
| `g_perm` | What sites may ask for | Privacy and protection, sixth group |
| `perm_ask` | Sites ask first | First value of each kind |
| `perm_block` | No site may ask | Second value of each kind |
| `perm_says` | Decides whether a site may ask to {what}; with "No site may ask", every request is refused without a question. | The sentence of each kind; {what} is the kind's row in the panel, in lower case |
| `takeback_name` | Take back an allowance that has not been used for | The name of `permissions.take_back_after_weeks` |
| `takeback_value` | {n} weeks | Its three values |
| `takeback_says` | An "Always allow" that has not been used for this long is taken back, and the site has to ask again. | Its sentence |
| `answers_name` | Your answers to sites | The name of the list of answers |
| `place_name` | Your place | The name of `location.place`: `set_place_name` of the research on the location |
| `place_says` | What sites that you allow are told when they ask for your location. Nothing is sent to find it. | Its sentence: `set_place_says` |
| `place_none` | No place chosen | The state of the row when none is chosen, and the label beside the site button (`no_place_label`) |
| `place_choose` | Choose a place | The button of the row when none is chosen (`no_place_button`) |
| `place_change` | Change the place | The button when a place is chosen |
| `place_use` | Use this place | The button while the field is open |
| `place_field` | Town, or coordinates | The name of the field (`place_field` of the research on the location); it was "Coordinates, such as 61.498, 23.761" until the list of towns was in the build (issue #374) |
| `place_none_found` | No town of that name is in the list. You can type coordinates instead. For example: 61.498, 23.761 | Under the field, when no town begins as what was typed and a letter was typed |
| `place_bad` | This cannot be read as coordinates. Type the latitude, a comma and a space, then the longitude, with dots for the decimals. For example: 61.498, 23.761 | Under the field, when what was typed cannot be read |
| `place_beyond` | The latitude comes first and lies between -90 and 90. The longitude lies between -180 and 180. | Under the field, when a number is beyond 90 or 180 |
| `place_now` | Your place is now {place}. | Said afterwards, without moving the keyboard |
| `source_name` | Where your location comes from | The name of `location.source`: `set_source_name` of the research on the location |
| `source_says` | Decides where the position comes from that sites you allow are told: the place you chose, or this computer's location service, which finds it. | Its sentence (`set_source_says`) |
| `source_place` | A place you choose | Its usual value (`set_source_place`) |
| `source_system` | This computer's location service | Its other value (`set_source_system`) |
| `source_leaves_windows` | The browser sends nothing itself. Windows finds the position. Microsoft says that while its location service is on, this computer sends location information, nearby Wi-Fi networks and routers, mobile masts and your internet address to Microsoft, after removing what identifies you or the computer, and that this may be shared with the providers of location services that Microsoft works with. Microsoft also says that when a program uses the location and you are signed in with a Microsoft account, your last known location is saved to the cloud. | What leaves the computer with `system` on Windows (`set_leaves_windows`). It names Windows and Microsoft, which is the exception to EX3 |
| `source_leaves_linux` | The browser sends nothing itself. This computer's location service finds the position. It may ask one or more services on the internet to do that; which ones is set on this computer, not in the browser. | The same on Linux (`set_leaves_linux`) |
| `source_reset_warning` | Sites that you allowed to know your location while it came from this computer's location service will be asked again. | In the question of "Put all settings back", under the row of `location.source`, when it was `system` |
| `place_gone` | No place is chosen now. | Said after the place was put back |
| `answers_says` | Every site you have answered with "Always allow" or "Block", with what it asked for. | Its sentence |
| `answers_empty` | You have not given any site a lasting answer. | In the place of the rows, when the list is empty |
| `answers_unused` | Not used while no site may ask for this. | In a row that says "always allowed", while its kind is set to "No site may ask" (EP9) |
| `q_answers_all_heading` | Remove all {n} answers? | The question before the whole list is emptied |
| `q_answers_all_body` | Sites you blocked will be able to ask again, and sites you allowed will have to ask again. | That question |
| `g_engine` | Search engine | Search: the group, and the name of `search.engine` |
| `engine_says` | What you type in the address field that is not an address is sent to this search engine when you press Enter. | Its sentence |
| `palette_name` | Palette | The name of `appearance.palette` |
| `palette_says` | Sets which palette the browser's own windows are drawn in; web pages are not told. | Its sentence |
| `palette_fjord` | Fjord | Its first value |
| `palette_fjord_says` | Cool slate greys with a clear blue. Calm and familiar. | Under it |
| `palette_birch` | Birch | Its second value |
| `palette_birch_says` | Warm paper greys with a forest green. Soft and Nordic, easy on the eyes. | Under it |
| `palette_aurora` | Aurora | Its third value |
| `palette_aurora_says` | Neutral greys with a violet accent. A little more playful and distinct. | Under it |
| `palette_kaamos` | Kaamos | Its fourth value |
| `palette_kaamos_says` | For OLED screens: true black with an ice blue. Named after the Finnish word for the polar night. Dark only. | Under it |
| `contrast_theme` | Windows has a contrast theme on, so the system's colours are used. The palette is used again when the theme is off. | Above the palettes, while the theme is on |
| `theme_kaamos` | Kaamos is dark only, so this choice does nothing while Kaamos is chosen. | Under the greyed choice |
| `g_colours_text` | Colours and text size | Appearance: the group of `appearance.theme` and `appearance.text_size` |
| `theme_name` | Colours | The name of `appearance.theme` |
| `theme_light` | Light | Its second value |
| `theme_dark` | Dark | Its third value |
| `theme_says` | Sets the colours of the browser's own windows; web pages are not changed. | Its sentence |
| `text_name` | Text size of the browser's own windows | The name of `appearance.text_size` |
| `text_says` | Makes the text of tabs, menus, panels and the browser's own pages larger, on top of the size the system sets; it does not change web pages. | Its sentence |
| `bar_name` | Show the bookmarks bar | The name of `appearance.bookmarks_bar` |
| `bar_newtab` | On the new tab page only | Its first value |
| `bar_always` | Always | Its second value |
| `bar_says` | The bookmarks bar is a row of your bookmarks under the toolbar. | Its sentence |
| `keys_name` | Commands and their keys | Keyboard: the name of the list |
| `keys_says` | Every command of the browser with the keys that carry it out; a key you change works at once, in every window. | Its sentence |
| `key_change` | Change | Button beside a key |
| `key_add` | Add a key | Button at the end of a command's keys |
| `key_press` | Press the new keys, or Escape to cancel. | In the row, while it waits for the new keys (EK2) |
| `key_taken` | {keys} is used by "{command}". | In the row, when the keys belong to another command (EK4) |
| `key_take` | Use it here instead | Button beside that line |
| `key_bad` | {keys} cannot be used: a key needs Ctrl or Alt with it, or must be a function key. | In the row, when the keys are not of a kind that can be used (EK3) |
| `key_system` | {keys} is kept by the system. | In the row, when the system keeps the keys (EK5) |
| `key_fixed` | These keys cannot be changed: Settings itself is used with them. | Beside a command whose keys are fixed (EK6) |
| `key_none` | No key | In the place of the keys, for a command that has none |
| `motion_name` | Motion | The name of `accessibility.motion` |
| `motion_reduce` | Reduce motion | Its second value |
| `motion_says` | With less motion, the browser's own windows do not slide or fade, and what shows that a page is loading stands still; web pages are not changed. | Its sentence |
| `motion_pages_name` | Ask websites for less motion | The name of `accessibility.motion_pages` (changed with #852) |
| `motion_pages_says` | Asks every web page to show less motion, which not every page does. Every page can tell that you asked, and few people do, so it helps to recognise you. | Its sentence (changed with #852) |
| `motion_system` | Your system asks for less motion. Websites are not told unless you turn this on. | The line under it, while the system asks and it is off (changed with #852) |
| `focus_name` | Stronger focus outline | The name of `accessibility.strong_focus` |
| `focus_says` | Draws a thicker outline, in two colours, around the control that the keyboard is on, in the browser's own windows. | Its sentence |
| `contrast_name` | Contrast | The name of `accessibility.contrast` |
| `contrast_high` | High contrast | Its second value |
| `contrast_says` | Draws the browser's own windows in high-contrast colours, also when the system does not ask for them; web pages are not changed. | Its sentence |
| `zoom_name` | Zoom for web pages | The name of `accessibility.zoom` |
| `zoom_says` | Opens every web page larger or smaller by this much; a page can work out that it is zoomed. | Its sentence |
| `g_version` | This version | About, first group |
| `whatsnew_name` | What is new in this version | Button; it opens the list in place |
| `whatsnew_says` | Lists what changed in this version; it comes with the browser, and opening it fetches nothing. | The sentence beside it |
| `g_texts` | Terms and privacy | About, second group |
| `terms_says` | The terms of use of this browser, in every version, with the one you accepted marked. | The sentence beside the button that opens the terms |
| `privacy_says` | The privacy notice of this browser, in every version, with the one you were shown marked. | The sentence beside the button that opens the privacy notice |
| `versions_heading` | Versions | Above the list of versions of each text (EB4) |
| `versions_from` | Applies from {date} | In a row of that list |
| `versions_accepted` | You accepted this version on {date}. | In the row of the terms that the record names |
| `versions_shown` | You were shown this version on {date}. | In the row of the privacy notice that the record names |
| `versions_installer` | in the installer | After the date, in brackets, when the installer asked |
| `versions_read` | Read | Button in each row |
| `g_licences` | Licences | About, third group |
| `licences_name` | Licences and notices | Button; it opens the page of licences |
| `licences_says` | The licences and notices of every part of this browser, and the address of its source code. | The sentence beside it |
| `g_report` | Problems | About, fourth group |
| `report_name` | Report a problem | Button; it opens the report of #77 |
| `report_says` | Opens a report that you can read in full before anything is sent. | The sentence beside it |
| `reset_button` | Put all settings back | At the end of General (ER2) |
| `reset_q_heading` | Put all settings back? | The question (ER4) |
| `reset_q_changes` | These settings will change: | Above the rows of the question |
| `reset_q_none` | No other setting has been changed. | In the place of the rows, when the question lists nothing: only settings of the box were changed, or only a check that is off by default (EU6) |
| `reset_row` | {name}: "{from}" becomes "{to}". | One row for each setting that will change |
| `reset_keys` | Keyboard: {n} commands get their own keys back. | One row for all keys that were changed |
| `reset_warn_close` | Cookies and site data will again be deleted when you close the browser, and you will be signed out of every site that is not on "Sites to keep". | Under the row of `site_data.clear_on_close`, when it goes back to deleting |
| `reset_warn_updates` | This browser will again ask its makers' server about once a day whether there is a newer version. | Under the row of `updates.automatic`, when it goes back to on |
| `reset_warn_lists` | This browser will again ask its makers' server about once a day for newer blocking lists. | Under the row of `blocking.update_lists`, when it goes back to on |
| `reset_warn_engine` | What you search for will be sent to {engine}. | Under the row of `search.engine` |
| `reset_warn_tabs` | The pages of your tabs will be loaded again at every start. | Not used today: the usual value of `startup.open` loads nothing. Kept for the day that changes |
| `reset_box` | Also put back the text size and the settings under Accessibility | A box, not ticked, when one of those settings has been changed (ER6) |
| `reset_untouched` | Not touched: your protection mode ({mode}), history, bookmarks, downloads, passwords, cookies and what sites have stored, your answers to sites, and the lists "Sites to keep", "Sites where blocking is off", "Sites where embedded sites are allowed" and "Sites that may open new tabs". | Under the rows, always |
| `reset_fixed` | Settings that are fixed in the file fixed-settings.json stay as they are. | Under that, when the file fixes a setting |
| `reset_checks` | The two checks under About and under Privacy and protection stay as you set them. | Under that, where both checks are off by default in this profile, shown in this copy and not fixed by the file (EU6) |
| `reset_check_updates` | The check for updates under About stays as you set it. | In its place, where that holds of the check for updates alone (EU6) |
| `reset_check_lists` | The updating of the blocking lists under Privacy and protection stays as you set it. | In its place, where that holds of the updating of the lists alone, as in a copy that has no switch for updates (EU6) |
| `reset_yes` | Put all back | The answer that puts back |
| `reset_nothing` | Nothing to put back: no setting has been changed. | Said, and shown beside the button, when nothing has been changed (ER7) |
| `reset_done` | The settings were put back. | Shown beside the button and said, afterwards |
| `reset_none_done` | Nothing was put back. | The same, when the question listed nothing and the box was left as it was (ER8) |
| `reset_undo` | Undo | Button beside the line `reset_done` (ER8) |
| `reset_undone` | Your settings are as they were before. | Said after "Undo" |
| `new_heading` | Two new settings | Heading of the view of section 9 |
| `new_intro` | This version can check for updates and for newer blocking lists by itself. Neither is on unless you turn it on. You find both again in Settings, under About and under Privacy and protection. | Under that heading |
| `new_done` | Done | Button under the two switches |
| `none_language` | This browser is in English only for now, so it has no language setting. | After the line that says how many were found, for a search about languages (EF7) |
| `none_telemetry` | This browser has no telemetry, so there is no setting for it. | The same, about telemetry |
| `none_account` | This browser has no account and no sync. | The same, about an account or sync |
| `none_crash` | A crash report is sent only if you say yes after a crash, each time; there is no setting for it. | The same, about crash reports |
| `none_tabs` | Tabs are along the top; there is no setting for where they are. | The same, about where the tabs are |
| `none_extensions` | This browser has no extensions yet. | The same, about extensions |
| `none_passwords` | This browser has no password manager yet. | The same, about passwords |
| `none_video` | This browser cannot play protected video yet. | The same, about protected video |

One hundred and ninety-four strings (changed with own requests, #233: two more, for the sentence of EU6 where it names one check). The tone of voice is the owner's; a change of words must not change what a sentence states.

The words of the Network group (changed with the proxy, #539); the model does not have them.

| Name | Text | Where |
| --- | --- | --- |
| `group_network` | Network | Heading of the group |
| `set_proxy_name` | Proxy | Name of `network.proxy` |
| `set_proxy_says` | Decides whether this browser connects to sites itself or sends everything, names included, through a proxy, which then sees which sites you contact. | Its sentence |
| `proxy_none` | No proxy | A value |
| `proxy_system` | The system's proxy settings | A value |
| `proxy_manual` | A proxy you set | A value |
| `set_server_name` | Proxy server | Name of `network.proxy_server` |
| `set_server_says` | The proxy that everything is sent to when you set one; your user name and password reach it unencrypted. | Its sentence |
| `server_kind` | Kind | Label of a field; its values are "HTTP" and "SOCKS5" |
| `server_host` | Server | Label of a field |
| `server_port` | Port | Label of a field |
| `server_user` | User name (optional) | Label of a field |
| `server_incomplete` | Pages will not load until the server and the port are filled in. | Under the fields |
| `set_bypass_name` | Sites that do not use the proxy | Name of `network.proxy_bypass` |
| `set_bypass_says` | These sites are contacted directly, so they see your internet address and your system looks up their names. | Its sentence |
| `system_uses` | Your system names {server}. | Under the choice |
| `system_only` | Your system's proxy {server} can be used only for {only} addresses. Nothing is sent to {other} addresses, so those pages will not load. | Under the choice, in place of `system_uses` and `system_unreadable` |
| `system_none` | Your system names no proxy, so this browser connects directly. | Under the choice |
| `system_env_only` | Only the proxy environment variables are read, not your desktop's settings. | Under the choice, on Linux |
| `system_script` | Your system uses a setup script for its proxy, which this browser cannot run. Pages will not load until you turn the script off or choose another setting here. | Under the choice, and on the error page |
| `system_detect` | Your system is set to detect a proxy automatically, which this browser cannot do. Pages will not load until you turn detection off or choose another setting here. | Under the choice, and on the error page |
| `system_unreadable` | Your system's proxy settings cannot be used. Pages will not load until you choose another setting here. | The same |
| `proxy_unreadable` | Your settings cannot be read, so the browser does not know whether you use a proxy. Pages will not load until you choose here. | Under the choice, and on the error page |
| `system_star` | Your system's exception “*” is not used: everything goes through the proxy. | Under the choice |
| `proxy_opened_downloads` | Programs that open a download do not use the browser's proxy. | Under the choice, while a proxy is set |
| `proxy_certificates` | While a proxy is set, a certificate that was revoked is not noticed, and a site whose server leaves out its intermediate certificate does not load. A root certificate that a workplace installed still works. | Under the choice, on Windows, while a proxy is set |
| `proxy_off_question` | Stop using the proxy? | Heading of the question of EG6 |
| `proxy_off_says` | Sites will see your internet address, and your system will look up their names. | Under that heading |
| `proxy_off_yes` | Stop using the proxy | Its second button, beside "Cancel" |
| `password_question` | The proxy asks for a password for {user}. | When the proxy wants one |
| `password_field` | Password | Label of the field under `password_question` |
| `password_yes` | Use this password | The button beside that field |
| `proxy_down` | The proxy did not answer. The page was not loaded, and nothing was sent around the proxy. | Error page |
| `proxy_refused` | The proxy refused the user name or password. Nothing was sent around the proxy. | Error page |
| `proxy_bad` | The proxy cannot be used as it is set. Nothing was sent around it. | Error page |
| `onion_no_proxy` | An address ending in .onion can be opened only through a proxy that reaches it. | Error page |
| `reset_proxy_kept` | Your proxy settings are not changed. | In the question of ER4 |

### 12.2 Words taken from the other specifications

| Name there | Text | From |
| --- | --- | --- |
| `mode_group` | Protection mode | The first-run screen, section 12 |
| `mode_uf` | User-friendly | The first-run screen, section 12 |
| `uf_1` | You stay signed in to sites when you close the browser. | The first-run screen, section 12 |
| `uf_2` | A site shown inside another site, such as an embedded video, cannot use its cookies to follow you from one site to the next. | The first-run screen, section 12 |
| `uf_3` | A page without encryption opens, marked "Not secure". | The first-run screen, section 12 |
| `mode_pf` | Privacy first | The first-run screen, section 12 |
| `pf_1` | Every time you close the browser, cookies and site data are deleted, so you are signed out of every site. | The first-run screen, section 12 |
| `pf_2` | A site shown inside another site cannot store cookies at all. | The first-run screen, section 12 |
| `pf_3` | A page without encryption opens only after you agree. | The first-run screen, section 12 |
| `pf_warning` | Some sites will not work properly, and some logins will not be kept. | The first-run screen, section 12 |
| `cmp_embedded` | Cookies of a site shown inside another site | The first-run screen, section 12 |
| `cmp_embedded_uf` | Kept apart for each site it is shown in | The first-run screen, section 12 |
| `cmp_embedded_pf` | Not stored and not sent | The first-run screen, section 12 |
| `cmp_close` | Cookies and site data when you close the browser | The first-run screen, section 12 |
| `cmp_close_uf` | Kept | The first-run screen, section 12 |
| `cmp_close_pf` | Deleted, except for sites you choose to keep | The first-run screen, section 12 |
| `cmp_http` | Pages without encryption | The first-run screen, section 12 |
| `cmp_http_uf` | Opened, marked "Not secure" | The first-run screen, section 12 |
| `cmp_http_pf` | Tried with encryption first; opened without it only after you agree | The first-run screen, section 12 |
| `cmp_blocking` | Blocking ads and trackers | The first-run screen, section 12 |
| `s1_terms_heading` | Terms of use | The first-run screen, section 12 |
| `s1_privacy_heading` | Privacy notice | The first-run screen, section 12 |
| `full_version` | Version: {id} | The first-run screen, section 12 |
| `about_version` | Version {version} | Own requests, section 10.3 |
| `about_newest` | This is the newest version. | Own requests, section 10.3 |
| `about_waiting` | Version {version} has been downloaded. It is installed when you next start the browser. | Own requests, section 10.3 |
| `about_last` | Last checked: {when} | Own requests, section 10.3 |
| `about_failed` | Updates could not be checked since {date}. | Own requests, section 10.3 |
| `updates_switch` | Check for updates automatically | Own requests, section 10.3 |
| `updates_note` | About once a day, this browser asks its makers' server whether there is a newer version, and downloads it if there is. The question is the same from every copy of this browser and says nothing about you. A download shows only which kind of computer it is for. The server sees the internet address it comes from, as every server does. | Own requests, section 10.3 |
| `updates_off` | Automatic checks are off. This browser learns of security fixes only when you press "Check now". | Own requests, section 10.3 |
| `check_now` | Check now | Own requests, section 10.3 |
| `packaged_note` | Updates for this copy come from where you installed it. | Own requests, section 10.3 |
| `lists_switch` | Keep the blocking lists up to date | Own requests, section 10.3 |
| `lists_note` | About once a day, this browser asks its makers' server for newer lists of ads and trackers to block. The request is the same from every copy of this browser and says nothing about you. The server sees the internet address it comes from, as every server does. | Own requests, section 10.3 |
| `lists_date` | Lists from {date} | Own requests, section 10.3 |
| `lists_off` | The lists are not being updated. Ads and trackers that are newer than {date} may not be blocked. | Own requests, section 10.3 |
| `row_location` | Use your location | Permission prompts, section 13 |
| `row_camera` | Use your camera | Permission prompts, section 13 |
| `row_microphone` | Use your microphone | Permission prompts, section 13 |
| `row_notifications` | Show notifications | Permission prompts, section 13 |
| `row_clipboard` | Read your clipboard | Permission prompts, section 13 |
| `state_always` | always allowed | Permission prompts, section 13 |
| `state_block` | blocked | Permission prompts, section 13 |
| `btn_remove` | Remove | Permission prompts, section 13 |
| (sugg_label) | Show suggestions from {engine} as you type | The address field, section 6.2; it gives its words no names |
| (sugg_says) | Each letter you type in the address field is sent to {engine} as you type it, before you press Enter. | The address field, section 6.2; it gives its words no names |
| (sugg_what) | What is sent | The address field, section 6.2; it gives its words no names |
| (sugg_sent) | Sent to {engine}: the text in the address field, each time it changes while you type. As with any connection, {engine} also sees your IP address and the name and version of this browser. | The address field, section 6.2; it gives its words no names |
| (sugg_not_sent) | Not sent: cookies, or anything else that identifies you or this copy of the browser; the page you are on; your history, bookmarks or open tabs; anything you type in a private window; text that looks like an address or the path of a file, from its first dot, slash or colon on; text with an @ sign in it; text you paste, until you type after it. | The address field, section 6.2; it gives its words no names |
| (sugg_none) | {engine} does not offer suggestions. | The address field, section 6.2; it gives its words no names |
| (sugg_changed) | Turned off because the search engine changed. | The address field, section 6.2; it gives its words no names |

Fifty-two. Not in this table, because they are not written yet: the one line about each search engine, which comes from the file of engines (EQ1); the lines that say what changed in a version of the legal texts (EB4); what is new in a version (EB3); and the words of the two things of EP10.

## 13. What a screen reader is given

The types are those that [section 10 of the site button](site-button.md#10-what-a-screen-reader-announces) uses, for the tree of named, typed elements of [the route for screen readers](../accessibility-route.md); nothing here has been heard.

**ED1. The page** is a document named "Settings". The search field is a text field with the name "Search settings". The list of categories is a `List` named "Categories", and each entry gives its name, its place among the seven, and whether it is the one shown.

**ED2. A category is a `Group`** with its name, and each group under a heading is a `Group` with the heading's words.

**ED3. Nothing a person needs is in text that Tab passes over.** Text that is not a control is skipped by the Tab key ([rule SA5 of the site button](site-button.md#10-what-a-screen-reader-announces)). So each setting's sentence, and every line under it, is also the description of its control: a `Switch` has the label as its name, on or off as its state, and as its description the sentence, then "Changed by you" if it is, then the fixed line if it is fixed. The words "On" and "Off" in the switch are its state and no part of its name. The two modes are a group named "Protection mode" of which one is chosen, each with its paragraph as its description.

**ED4. A button that stands many times on the page has a name that says which.** "Put back" is named "Put back: Colours"; "Remove" is named "Remove example.org". What does the same thing has the same name everywhere.[1]

**ED5. What follows from the person's own act is said without moving focus,** as a `Status`:[1] the line of the search, the two lines after a switch of the mode, "Turned off because the search engine changed.", "The settings were put back.", "Nothing was put back.", the line after a site was taken off "Sites to keep", "Cleared.", and the fixed line when a fixed switch is pressed.

**ED6. A question is a `Dialog`** named by its heading, with its lines as its description, read when it opens; then "Cancel, button", which has focus.

## 14. Tests

**ET1. The tables of this document as unit tests.** Every row of sections 5.5, 6.3, 7.3, 8.2, 9.2 and 10.3 is a test of the function that the row describes, and the tables of section 5 are the test data for the tree. A row that the real code decides differently is a finding, and either the rule or the table is corrected in this document in the same pull request as the code. The model is deleted when these exist ([follow-up 16](#17-proposed-follow-ups)).

**ET2. Opening Settings sends nothing.** By the method of [test T1 of the address field](address-field.md#91-t1-typing-with-default-settings-causes-no-network-request): the program is watched from outside while a script opens Settings, shows each of the seven categories, types in the search field, presses the button of EF11, opens and cancels each question, and closes the tab. The log must show no network connection. The control is a run that presses "Check now" against the stand-in host of [own requests](../own-requests.md#16-proposed-follow-ups), which must show one.

**ET3. Every setting says what it does.** A test walks the tree in a build and fails if a setting that is shown has no sentence, if its sentence is more than one sentence and it is not one of the four of EE2, if a switch's label names a state, or if a thing that section 4.3 marks as sent by the browser has a sentence that names no receiver, the three kinds of EE3 apart.

**ET4. Every word finds its setting.** For each setting that is shown and each word of its name and its sentence, a search for that word alone finds it. A search for each phrase of section 6.5 brings its sentence. A search for "donate" brings nothing.

**ET5. Putting back.** The sweep of section 7.3, on the real settings; and by hand, the question of 7.2 read against what then happens.

**ET6. The file.** The rows of section 8.2 with a real file; that a file written while the browser runs changes nothing until the next start; that with both entries "off" test UT5 of own requests sees no request, "Check now" included, since there is none to press.

**ET7. The keyboard, in the window.** The runs of section 10.3, with real key presses, and the whole page walked with Tab alone at 200% text size.

**ET8. The words.** No string holds a name or mentions donations; the strings of section 12.2 are the same constants that the other screens use.

**ET9. Names and types.** The tree that a screen reader is given has the names, types and descriptions of section 13 ([the check of the accessibility route](../accessibility-route.md)).

**ET10. A profile from before.** A profile made by a build without the two checks, opened by a build with them, has both off, shows the view of section 9 once and never again, and sends nothing until a switch is turned on and the wait of own requests has passed. A profile made by a build with one usual value, opened by a build in which that usual value sends more, keeps the old value in force (EN5). A new profile of a build that has both checks off by default has both off, shows no view of section 9, and makes no own request until a switch is turned on and the wait of own requests has passed, or "Check now" is pressed; "Put all settings back" leaves both as they are, and a file that says "on" turns neither on (changed with own requests, #233: a new sentence).

The model has a second script that breaks it on purpose, 91 times, each time one rule that a row, a sweep or a check of its own covers, and expects the examples to fail each time. They do. Twenty-nine of them are faults that a second reader tried and that the examples at first let pass; each has its check now. (Changed with own requests, #233: there were 70. Five were reworded and twenty-one added, for the usual value of the two checks, for putting back and for the file. Thirteen of the twenty-one came after a second reader of this change broke eleven copies of the model that the examples let pass.) A rule whose only evidence is a printed row or a drawing is not checked by a program: comparing the output with `expected.txt` shows that such a row changed, and a person has to say whether it should have.

## 15. What this needs from the browser's engine and the window

The code was read on `dev` at commit `de43d66508`, on 11 December 2026, and the files of the window (`preck/shell`) and `docs/shell.md` again at `5604c1a42d`, which brought the new tab page and the welcome page (#78). It was read, not run, and only the files named were looked at, so "not found" means not found there.

| Needed for | What was found | What is missing |
| --- | --- | --- |
| EN2: a profile, and a file of settings | The window "sets no configuration or storage directory" ([docs/shell.md](../../shell.md#what-is-there-and-what-is-not)); `Opts::storage_directory` in `components/config/opts.rs` says a temporary directory is used when none is given | A profile folder; the settings file, which is the window's own and not the engine's |
| EE5: a change takes effect at once | `Servo::set_preference` in `components/servo/servo.rs` replaces the engine's preferences while it runs; `ServoBuilder::preferences` sets them at the start | Which settings of this document become a preference of the engine is not settled. The three of the mode need engine work first ([section 14 of the first-run screen](../first-run.md#14-what-this-needs-from-the-browsers-engine-and-the-window)) |
| EV1: colours, and telling pages | `WebView::notify_theme_change` in `components/servo/webview.rs` takes `Theme`, which is light or dark (`components/shared/embedder/lib.rs`); `set_theme` in `components/layout/layout_impl.rs` makes it the page's colour scheme. The window draws its palettes in light and dark and reads the system's choice (#550) | Telling pages: calling the engine for every tab when the setting changes |
| EY1, EY3, EY5: motion and contrast | The same file of the layout code sets `prefers_contrast: PrefersContrast::NoPreference` for every page; `prefers_reduced_motion` follows the preference `layout_prefers_reduced_motion`, also in pages that are open (changed with #852) | A way to tell pages of contrast, if it is decided that they should be told |
| EY4: zoom | `WebView::set_page_zoom` in `webview.rs`; its comment says it "will adjust the `devicePixelRatio` of the page" | Applying the setting to every tab as it opens |
| EK: commands and keys | `preck/shell/src/commands.rs` holds the window's commands in one list, each with a name such as `navigation.back`, a label and its keys, and a test that no two share a key. The keys are constants | Keys read from the settings; the list of #73 |
| EO: focus on every control | `preck/shell/src/focus.rs` keeps the window's own idea of where the keyboard is, because the toolkit gives it to a text field and to nothing else | The controls of this page: a switch, a list that opens, a group of two choices, a question |
| EX1: one text module | `preck/shell/src/strings.rs` | The strings of section 12 |
| EP8: clearing | `SiteDataManager` in `components/servo/site_data_manager.rs` has `site_data`, `clear_site_data` and `clear_cookies`; `NetworkManager::clear_cache` clears the cache | Used as it is by `Engine::clear_cookies_and_site_data` and `Engine::clear_cache` (issue #358); the engine lists the storage of a page that is a file under no site, so that is not cleared |
| EG3: the default browser | The welcome page of the window has a box "Make this my default browser", not ticked; "Continue" with it ticked says "Making this the default browser is not possible yet." (`preck/shell/src/start_page.rs`, `strings.rs`). Nothing asks the system | Asking the system, and asking it to change, on Windows and on Linux |
| EG5: the line on the new tab page | The new tab page of the window shows pinned sites and no count: the line "is **not there**, because there is no blocker to count" ([docs/shell.md](../../shell.md#the-new-tab-page-and-the-welcome-page)) | The blocker, its count, the line, and then the switch |
| Section 5.8: a site that opens `mailto:` links | `dom_navigator_protocol_handlers_enabled` is `false` in `components/config/prefs.rs` | Nothing, while it stays off |

## 16. For the owner, and for the lawyer

**No decision is needed to build the page.** Nine things are the owner's to know. The owner has asked the team to go by its own recommendations; each note says what this document does, and each can be overruled.

1. **The words are proposals.** Every sentence of this document's own is in section 12.1. A change of words must not change what a sentence states.
2. **The list of categories stands at the left of the page.** Decision 1 rules out sidebars and side panels of the window. This list is part of a page and not of the window. **Taken:** at the left. If decision 1 is read to cover it, the list becomes a row under the search field, and nothing else changes.
3. **The browser opens a new tab when it starts,** in both modes, and bringing back the tabs of last time is a choice (EG1). **Taken:** a new tab.
4. **Putting everything back leaves the three lists alone, and leaves text size and Accessibility alone unless a box is ticked** (ER6, ER7). **Taken:** as written. It means the button does less than Chrome's or Firefox's (section 7.5).
5. **The file fixes two switches and nothing else, and where it fixes updates to off there is no "Check now"** (EA1, EA5). The second half changes what own requests says of that button. **Taken:** as written, with a line asked of that specification. Where a check is off by default the file can turn it off and not on (EA9), until the lawyer has answered question 1 (changed with own requests, #233: this used to speak of a profile that is older than the checks).
6. **A person whose profile is older than the checks is shown one tab, once** (section 9). It is one more time the browser speaks first. **Taken:** as written. The case does not arise if the checks ship with the first release.
7. **Every build carries every version of the two legal texts** (EB4). **Taken:** as written, for #178 to arrange and the lawyer to confirm.
8. **The list of engines.** Which engines Settings offers, and what it says of each, is in [the page on the search engines](search-engines.md) (issue #2666).
9. **The button that shows what can leave** (EF11) is this document's own idea. **Taken:** kept. It can be dropped without touching anything else.

**Questions for the lawyer.** They are questions; this document does not answer them.

| # | Question |
| --- | --- |
| 1 | May a file written by an administrator turn a check on for a person who has not turned it on themselves, in a profile in which it is off by default? (Changed with own requests, #233: the question used to be about a profile that is older than the checks. A second question comes with it: may the file hold a check on that its person turned off, in a profile of a release that has the check on by default? This document lets it, as before (EA3); such a switch is on neither by default nor by its person's act.) This document takes the answer to be no until it is given (EA9). If it is yes, the file's "on" can be in force in such a profile, and the view of section 9 shows that switch as fixed. |
| 2 | Does the view of section 9, in which both switches are shown once and are off, count as having asked the person (question 2 of own requests)? |
| 3 | Are the two sentences "You accepted this version on {date}." and "You were shown this version on {date}." right as statements of what the record holds (EB4)? |
| 4 | Should the browser carry earlier versions of the two texts in full, or only the list, beside the archive of #178 (EB4)? |
| 5 | The sentences of section 6.5 about telemetry and crash reports, and the sentence of the new tab page's count, say what the browser does. Do they have to be compared with the privacy notice in the way [section 11.4 of own requests](../own-requests.md#114-how-the-comparison-is-made) sets out? This document assumes yes. |

## 17. Proposed follow-ups

None has been filed.

1. **For #73, commands and keys:** the list that the Keyboard category draws on, its groups, and each command's own keys; which keys each system keeps (EK5); a key for Settings and Ctrl+F for its search field; that the four commands of EK6 are fixed; where the zoom of one page is kept (EY4); how the list of commands is walked from the keyboard (EO3).
2. **For #77, the broken-site flow:** the report that "Report a problem" opens, and where a problem with the browser itself is reported (EB6).
3. **For #78, the new tab page and the welcome page:** the switch `new_tab.blocked_count` (EG5); and the words for the default browser: the welcome page of the window, as built, offers a box "Make this my default browser", and this page has a button "Make this the default browser". It is the same act; the two should be worded from one string, or be apart on purpose.
4. **For #75, the site button:** the three places its buttons lead to (EL7); the proposals that [follow-up 3 of the first-run screen](../first-run.md#17-proposed-follow-ups) made to it stand as they are.
5. **For the specification of own requests:** a line in its rules UW6 and UO8 for a copy whose file fixes updates to off (EA5), and in its test UT5 for both fixed to off; the string `lists_failed` (EP7); the line "This copy does not check for updates." where its line for "off" names a button that is not there (EA4); what `about_failed` names as its date when no check has ever worked; that its follow-up 2 is answered here.
6. **For the UX direction:** one more row in the list of the times the browser speaks first (its section 5.12): the view of section 9.
7. **For the address field:** whether `about:settings` may carry a part that names a category, so that Back steps through categories (EL9); the one honest line of each engine, and who writes Qwant's (EQ1).
8. **For the first-run screen's specification:** its section 8.2 can point here for the page; its stand-in "The four settings of this mode" is "What this mode sets" here, since three are shown; its follow-up 18, the list of versions as a file, now also holds the full text of each version (EB4); and a note for its rule FC6: each of the three settings has two values, so a value set by hand is always that of the other mode, and a switch of the mode never changes such a setting, it only takes its mark away (EP2).
9. **For #82, palette and sizes:** the dark and the high-contrast colours; the stronger outline of EY2, in two colours; the four text sizes of EV2 in the script that checks sizes.
10. **For #81, the usability test:** its task "find a setting" is this page. Also: whether people use the search or the list; which words they type, to feed section 6.4; whether "Put back" and "Changed by you" are understood; whether the question of section 7.2 is read; whether the two switches of the checks are found.
11. **The installer and the updater (#221):** an option that writes `fixed-settings.json`; that an update leaves the file where it is; whether Windows' own ways of setting a thing for every account are wanted (section 8.3).
12. **The engine:** the gaps of section 15; and a decision, when pages can be told about contrast, whether they are (EY3). Motion was decided with #852 (EY5).
13. **The row of tabs,** when it is specified: whether a tab that is brought back at the start loads at once (EG1).
14. **For #177, crash reports:** the sentence of section 6.5 about them stays true only while a report is asked about each time.
15. **For #178 and #179:** every version of the two texts in every build (EB4); the page of licences (EB5).
16. **Delete the model** in `docs/design/ux/settings/model/` when the unit tests of ET1 exist. **Done with issue #285:** the tables of sections 5.5, 6.3, 7.3, 8.2, 9.2 and 10.3 are unit tests in `preck/shell/src/settings/`, and the directory is gone. Its sources stay in the history of the repository, at the commit before the one that deleted them.
17. **Phase 4:** the switch for protected video and its "Reset" (EP10), with their words.
18. **The profile:** what the browser does when the settings file cannot be read. This document recommends saying so on the page, keeping the file, and deleting nothing at close in that run. Pages do not load in such a run until a proxy choice is made, "No proxy" included ([the design of proxy settings](../proxy.md), rule XP3; changed with the proxy, #539).
19. **Fingerprinting:** when the first protection exists, what Privacy first tells pages about colours and zoom (EV1, EY4).

## 18. Assumptions and limits

- **Nothing here has been built, and nobody has used it.** The tables that the model printed (in sections 4.3, 5.1 to 5.7, 6.3 to 6.5, 7.3, 7.4, 8.2, 9.2, 10.2, 10.3, 11.2 and 12) and the seven drawings come from a model in another language than the browser's. Section 14 exists to catch the differences.
- **This document is not legal advice and contains no legal text.** The questions of section 16 are the author's guesses at what a lawyer will want to settle.
- **The other specifications are taken as they stood on `dev` at commit `5604c1a42d`.** Where this document shows their words, it shows them as they were then. (Changed with own requests, #233: the specification of own requests is the exception. It is taken as the change for issue #233 leaves it.)
- **Judgements, not findings:** the list of categories at the left (EL2); opening on General (EL3); one settings tab for a window (EL1); "A new tab" as the usual value at the start (EG1); that the page says "Put back" for a value and never "default" (section 2); "Changed by you" for every setting (EE9); no button that reloads open pages (EP3); that "Remove all" asks and "Remove" does not (EP5); the three boxes of "Clear browsing data", none ticked, and that it clears the sites to keep as well (EP8); the two words "Sites ask first" and "No site may ask" (EP9); how text size and zoom are divided (EV2); the steps of text size and of zoom; that a key needs Ctrl or Alt, and that four commands are fixed (EK3, EK6); two values for motion and for contrast (EY1, EY3); earlier versions of the texts in the browser, and no word of its own for a change that matters (EB4); that taking a site off "Sites to keep" says what follows and does not ask (EP5); that each list is one stop (EO3); that a file's "on" is not in force where a check is off by default (EA9); that "set" is read as "fix" (section 8); the condition under which the switch for suggestions is shown (EQ2); beginnings of words, no ranking, and every other word of section 6.4 (EF3 to EF5); the eight subjects of section 6.5; the button of EF11; where "Put all settings back" stands, what it leaves alone, the box, and "Undo" (section 7); one file, two names, its name and its place, and no "Check now" where it fixes updates to off (section 8); one tab, once, with both switches off (section 9); that arrows do not choose (EO4); Ctrl+F; every word of section 12.1.
- **Words that differ from a proposal made elsewhere.** [Section 8.2 of the first-run screen](../first-run.md#82-the-settings-page) used "The four settings of this mode" as a stand-in; this document has "What this mode sets". Its other stand-ins ("Changed by you", "Put back", "Sites to keep", "Add a site", "Remove") and the words it proposed for the question and the two lines of its rules FC4 and FC5 are taken as they are.
- **What other browsers do** is taken from the record of what was seen on 10 December 2026 ([observations.md](observations.md)), in which the settings of Firefox, Chromium, Brave, Edge, Vivaldi and Mullvad Browser were looked at and those of no other, and which does not say where each of them puts its list of categories, and from their makers' pages, read on 11 December 2026. A statement about another browser is a statement about that day. Mozilla's help pages on refreshing, on its policies file and on restoring a session say they were last updated on 20 September, 23 October and 9 October 2026;[6][7][11] its pages on the default browser and on keyboard shortcuts bear no date that was relied on.[10][13] Google's three help pages bear the year 2026 and no day.[5][9][12] Microsoft's page on contrast themes says it was last updated on 29 August 2026,[16] and its page on Edge bears no date that was relied on.[15] The list of heuristics is dated 24 April 1994 and was last reviewed on 30 January 2024.[4] The W3C's guidelines are the Recommendation of 12 December 2024,[1] its draft on media queries is the Working Draft of 19 February 2026,[14] and its two patterns bear the year 2026.[2][3] Mozilla's policy templates bear no date that was relied on.[8]
- **Nothing was seen of how another browser's settings behave under a screen reader, at 200% text size, or with a file of policies in place.** What Firefox and Chrome do for administrators is taken from their help pages alone.
- **The engine's code was read, not run** (section 15), and only the files named.
- **What a page can find out because of a setting** is said for colours and zoom, where it is plain. Anything that changes the size of the page's area, text size among it, can be measured by a page as a size, as resizing the window can; this document does not list that for each setting.
- **A site can tell some settings from outside** by what happens: whether blocking is on, how new the lists are, which mode is on. The first-run screen and own requests say so of theirs; it holds for the settings here as well.
- **The model falls short of the rules in places,** which its README lists: it draws no sizes, keeps no record of whether a list is open, has no stop inside a list, so that no run of section 10.3 walks one (EO3), does not draw the lines that EP5, EP9 and EA4 put on the page after an act, and shows a list or the commands as found whole where the page shows the rows that match (EF5).
- **Judgements of the change that came with own requests** (changed with own requests, #233: a new item): that "Put all settings back" leaves a check alone wherever it is off by default, that the file cannot turn such a check on, that the drawings show a profile made today, and that Settings does not show the date on which a check was turned on. None of it was built or tried, and the first two rest on a question that is with the lawyer. Not specified: what the usual value of the check for updates is in a profile that was made by a copy that someone else updates, which has no such switch, when an ordinary copy opens it later.
- **The made-up values** are the folder `C:\Users\ana\Downloads`, version 1.4.2, the day and the time under it, the date of the lists, the sites `example.org`, `example.net`, `meet.example.net` and `news.example.org` with their answers, the engine "Example Search", the keys Ctrl+T, Ctrl+E, Ctrl+J, Ctrl+, and F9, the two commands "Settings" and "New tab" with their names, and the profiles of sections 7.3, 8.2 and 9.2.

## Sources

Each page was fetched on 11 December 2026. Under each is the wording this document relies on, copied from the page and compared with the page's text by a program before it was accepted. That check shows the words were on the page; whether they support what is said here is the author's reading.

<!-- sources: generated from the ledger -->

- [1] https://www.w3.org/TR/WCAG22 — W3C: Web Content Accessibility Guidelines (WCAG) 2.2
  - "Changing the setting of any user interface component does not automatically cause a change of context unless the user has been advised of the behavior before using the component."
  - "A mechanism is available for reviewing, confirming, and correcting information before finalizing the submission."
  - "Submissions are reversible."
  - "Color is not used as the only visual means of conveying information"
  - "Except for captions and images of text, text can be resized without assistive technology up to 200 percent without loss of content or functionality."
  - "Motion animation triggered by interaction can be disabled, unless the animation is essential to the functionality or the information being conveyed."
  - "is at least as large as the area of a 2 CSS pixel thick perimeter of the unfocused component or sub-component, and"
  - "A mechanism is available to remap the shortcut to include one or more non-printable keyboard keys (e.g., Ctrl, Alt);"
  - "status messages can be programmatically determined through role or properties such that they can be presented to the user by assistive technologies without receiving focus."
  - "Components that have the same functionality within a set of web pages are identified consistently."
- [2] https://www.w3.org/WAI/ARIA/apg/patterns/switch — W3C: ARIA Authoring Practices Guide, Switch Pattern
  - "Important: it is critical the label on a switch does not change when its state changes."
- [3] https://www.w3.org/WAI/ARIA/apg/patterns/radio — W3C: ARIA Authoring Practices Guide, Radio Group Pattern
  - "Right Arrow and Down Arrow: move focus to the next radio button in the group, uncheck the previously focused button, and check the newly focused button."
  - "So, when navigating through a radio group in a toolbar with arrow keys, the button that is checked does not change."
  - "Space: checks the focused radio button if it is not already checked."
- [4] https://www.nngroup.com/articles/ten-usability-heuristics — Nielsen Norman Group: 10 Usability Heuristics for User Interface Design
  - "Use words, phrases, and concepts familiar to the user, rather than internal jargon."
  - "Either eliminate error-prone conditions, or check for them and present users with a confirmation option before they commit to the action."
  - "Support Undo and Redo."
  - "The user should not have to remember information from one part of the interface to another."
- [5] https://support.google.com/chrome/answer/3296214?hl=en — Google Chrome Help: Reset Chrome settings to default
  - "Your saved bookmarks and passwords won't be deleted or changed."
  - "These steps won't provide a full reset. For example, some settings like fonts or accessibility won't be deleted."
  - "Content settings: Like letting a site show you pop-ups or use your microphone."
  - "Cookies and site data: Like items in an online shopping cart."
- [6] https://support.mozilla.org/en-US/kb/refresh-firefox-reset-add-ons-and-settings — Mozilla Support: Refresh Firefox - reset add-ons and settings
  - "It restores Firefox to its default state while keeping your essential data like bookmarks and passwords."
  - "If you've made accessibility customizations to Firefox, you may need to add them back after refreshing."
  - "These items and settings will be removed"
- [7] https://support.mozilla.org/en-US/kb/customizing-firefox-using-policiesjson — Mozilla Support: Customize Firefox using policies.json
  - "This article is intended for IT administrators who wish to set up Firefox on the computers within their organization."
  - "Policies can be defined in a JSON file called policies.json."
  - "where the EXE is located and place the file there."
  - "The policies.json method will not work if Firefox is already being managed using Group Policy."
- [8] https://mozilla.github.io/policy-templates — Mozilla: Policy templates for Firefox
  - "Enable or disable automatic application update."
  - "Turn off application updates."
  - "Locked: if true, the user cannot change the setting."
- [9] https://support.google.com/chrome/answer/9281740?hl=en — Google Chrome Help: Check if your Chrome browser is managed
  - "If your Chrome browser is managed, your administrator can set up or restrict certain features, install extensions, monitor activity, and control how you use Chrome."
  - "Check the bottom of the menu."
  - "If you see “Managed by your organization,” your browser is managed."
- [10] https://support.mozilla.org/en-US/kb/make-firefox-your-default-browser — Mozilla Support: Make Firefox your default browser
  - "If Firefox was unable to make itself the default browser, it will open the Windows Settings Default apps panel"
  - "Psst, Firefox isn't your default"
- [11] https://support.mozilla.org/en-US/kb/restore-previous-session — Mozilla Support: Restore previous session - Configure when Firefox shows your most recent tabs and windows
  - "You can choose whether Firefox restores your session automatically when it starts or only when you request it."
  - "Privacy tip: If someone else uses your computer, they may be able to access sites you were logged into."
- [12] https://support.google.com/chrome/answer/95314?hl=en — Google Chrome Help: Set your homepage and startup page
  - "Continue where you left off"
  - "You can set Chrome to open a New Tab page whenever you open a new window."
- [13] https://support.mozilla.org/en-US/kb/customize-keyboard-shortcuts-firefox — Mozilla Support: Customize keyboard shortcuts in Firefox
  - "Click the Restore defaults button at the bottom of the page to delete your customizations and restore Firefox keyboard shortcuts to their defaults."
  - "Click the X icon to delete an existing shortcut."
  - "eliminate conflicts with other software"
- [14] https://www.w3.org/TR/mediaqueries-5 — W3C: Media Queries Level 5 (working draft)
  - "Media features that reflect operating system preferences are a fingerprinting risk"
  - "queries reflect affordances for a range of special needs."
- [15] https://support.microsoft.com/en-us/accessibility/edge/accessibility-features-in-microsoft-edge — Microsoft Support: Accessibility features in Microsoft Edge
  - "The high visibility focus indicator creates a black and white outline around a focused element on a web page."
  - "Select the desired zoom level from the drop-down menu for Page zoom under Visibility."
- [16] https://learn.microsoft.com/en-us/windows/apps/design/accessibility/high-contrast-themes — Microsoft Learn: Contrast themes
  - "Do not confuse contrast themes with light and dark themes."
  - "to improve legibility, reduce visual fatigue, and support users who rely on high visual separation between foreground and background content."

<!-- sources: end -->
