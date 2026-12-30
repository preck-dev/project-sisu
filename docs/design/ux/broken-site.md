<!-- Copyright (c) Preck.Dev

     This Source Code Form is subject to the terms of the Mozilla Public
     License, v. 2.0. If a copy of the MPL was not distributed with this
     file, You can obtain one at https://mozilla.org/MPL/2.0/. -->

# Specification: when a site does not work: the messages, the pages and the report

- **Status:** a proposal, until the pull request that adds it is merged
- **Date:** 11 December 2026
- **Issue:** [#77](https://github.com/Preckster/project-sisu/issues/77)
- **Builds on:** [the UX direction](../ux-direction.md), principles 3, 4, 6 and 7, sections 5.6, 5.12 and 5.14, and its follow-up 6; [the specification of the site button](site-button.md), sections 4, 5.6 and 5.8, rules SC1, SC2, SC8, SB5 and SL7, and note 3 of its section 14; [the specification of the address field](address-field.md), rules S5 and S8; [the specification of the first-run screen](../first-run.md), section 7; [the specification of permission prompts](permission-prompts.md), rules PG3 and PA9; [the specification of settings](settings.md), rule EB6; [the specification of own requests](../own-requests.md), section 3.3 and rules UR2 and UR4; [the specification of the blocker's lists](../blocker-lists.md), rules BL7, BQ5 and BF4; [the note on the user agent](../user-agent.md), sections 3.3 and 4; and [the roadmap's privacy commitments](../../../ROADMAP.md#privacy-commitments)
- **Touches:** #75 (the site button), #76 (permission prompts), #79 (settings), #129 (the first-run screen), #176 (own requests), #177 (crash reports), #220 (the user agent), #222 (the blocker's lists), #248 (the blocker), #249 (what the engine tells the window about a request), #73 (commands and keys), #81 (the usability test), #172 (the privacy notice and the terms), and three things that have no issue yet: the public form, the public list of sites, and downloads

The engine is young, and many sites will not work in it for a long time. The UX direction asks that a person always learns why a site failed and can report it. This document settles what that means on the screen: the one line that says what the browser cannot do yet, the page shown when a page could not be loaded, the warning for a certificate that cannot be checked, the page that asks before a page is opened without encryption, what the browser shows while a page is slow, what a report holds, where a report goes while the makers have no host to receive it, and how reports become the public list of sites that the roadmap promises. Each rule has a short name (NM3, NC4, NR6 and so on) so that code, tests and review comments can point at it. The names begin with N so that they cannot be confused with the rules of the other specifications.

**Nothing in it sends anything by itself.** A report is a text that the person makes on a page of the browser, reads in full, copies, and posts themselves in a public form. The browser sends no report, keeps no copy, and counts nothing ([section 10](#10-where-a-report-goes)).

It is a specification for a browser that has no blocker, no settings, no report page and no list of sites yet. Nothing in it has been built, and nobody has used it. The engine cannot yet tell the window most of what these screens need to know ([section 16](#16-what-this-needs-from-the-engine-and-the-window)), and a sentence is shipped only when what it says is true ([NV3](#3-every-case)). It contains no legal text and no reasons of law; what is for the legal counsel is put as questions in [section 18](#18-for-the-owner-and-for-the-legal-counsel). Where a number, a choice or a wording is a judgement and not a finding, the text says so, and [section 20](#20-assumptions-and-limits) collects those places.

## In brief

| Question | Answer |
| --- | --- |
| What does a person see when the browser cannot do something? | One line under the toolbar, in the form "This browser cannot play protected video yet." It is shown when a page needs the thing, not when a page merely asks whether it is there. It has a button that closes it, and the line for a kind of address has one more, which copies the address ([section 4](#4-the-line-under-the-toolbar)). |
| And when a site refuses the browser by name? | The browser cannot tell: it reads no page to guess. A site that the makers have confirmed gets a line from a small list that comes with the browser; any other is reported by the person, from the site button ([NM2](#41-the-rules), [section 11](#11-the-public-list-of-sites)). |
| What does a person see when a page fails to load? | A page of the browser's own with a heading that names the trouble, one or two sentences on what happened, one or two on what to try, and "Try again". There are twelve such pages. Five of them wait for the engine: four until it can tell their cases apart, with the page that claims nothing standing in until then, and one until it tells the window of an answer with nothing in it. None shows an error code or a name out of the engine; the engine's own words are behind a "Details" button. Nine have a button that opens the report ([section 5](#5-a-page-that-could-not-be-loaded)). |
| May a person go on past a certificate warning? | Yes, behind a second step, for that one host and that one certificate, until the browser is closed, or in a private window until the last private window is closed. Not for a site that has told browsers always to reach it with encryption: for such a site no screen of the browser offers a way past, neither this warning nor the page of section 7 ([section 6](#6-the-certificate-warning), [NH8](#71-the-rules)). The site button's specification left this decision to this document. |
| When does the browser ask before it opens a page without encryption? | When a name typed without `https://` does not answer with encryption, in both protection modes; and in Privacy first for every address of a public host that begins with `http:`. It is one page. An answer holds for that host until the browser is closed, or the last private window. Addresses of the computer itself and of the local network are never asked about, and a site that has asked always to be reached with encryption is never offered without it ([section 7](#7-the-page-that-asks-before-a-page-is-opened-without-encryption)). |
| What does a report contain? | A report of a site always has six lines: that a site does not work, the host, what goes wrong, the browser's version and the kind of computer, the protection settings, and whether blocking is on for the site. Five more parts only if the person ticks them, the address of the page and the date of the blocker's lists among them, and a tick is on the page only when there is something behind it. Nothing is ticked in advance, and the text on the page is the whole report ([section 9](#9-the-report)). |
| Where does a report go? | Nowhere by itself. The makers have no host yet. The person copies the text and posts it in a public form, which needs an account with the service that hosts it and is readable by everyone; the page says both before the button that opens the form ([section 10](#10-where-a-report-goes)). |
| Is anything sent without a click? | No. Of ten acts on the report page, three cause a request: the buttons that open the public form, the public list and the private form. Each loads one fixed address that holds nothing of the report ([section 10.2](#102-what-each-act-sends)). |
| How do reports reach the roadmap's public list of sites? | Someone of the makers tries the site. A fault that was seen becomes a row of one public file: the site, what does not work, the cause, and what was done. A site that refuses the browser by name is written to, and the row says so ([section 11](#11-the-public-list-of-sites)). |
| What about dangerous sites? | The browser has no protection against them yet, and must not look as though it had. The blocker never stops the tab's own document. This document sets the frame for the day the roadmap places that protection ([section 8.3](#83-dangerous-sites)). |
| What about crash reports? | They are another thing, with their own consent (#177). A report of this document holds nothing that a crash leaves behind, and the question after a crash holds nothing about a site ([NR12](#91-the-rules)). |
| What is for the owner? | Five notes in [section 18](#18-for-the-owner-and-for-the-legal-counsel). No decision is needed to merge this document. The largest note: reports need someone who reads them. |

## 1. What issue #77 asks for, and where it is

| Issue #77 and its ticket ask for | Where |
| --- | --- |
| The wording for each case of section 5.14 of the UX direction | [Section 3](#3-every-case) lists the cases, twenty-six of them once the four of section 5.14 are taken apart. The words are in sections 4 to 8, and every string is in [section 14](#14-every-word) |
| What a report contains, shown to the person in full before it is sent | [Section 9](#9-the-report): the parts ([9.2](#92-the-parts-of-a-report)), the page ([9.3](#93-the-report-page)), four reports worked ([9.4](#94-reports-worked)) |
| Where it goes while there is no host | [Section 10](#10-where-a-report-goes) |
| How reports relate to the public list of sites in the roadmap | [Section 11](#11-the-public-list-of-sites) |
| Nothing is sent without a click | [NW1](#101-the-rules), the table of [section 10.2](#102-what-each-act-sends), and test [NT2](#15-tests) |
| Crash reports have their own consent; the two are kept apart (#177) | [NR12](#91-the-rules) |
| Plain British English; no product name | [NV1](#3-every-case), which also says what of it a program checks |

Other documents handed something to this one. Each is answered here.

| Handed over by | What | Where it is answered |
| --- | --- | --- |
| [The site button](site-button.md#15-proposed-follow-ups), follow-up 5 | Step 2 of "Site not working?" | [NR1](#91-the-rules): it opens the report page |
| The same | Whether the list of blocked requests goes into a report | [NR4](#91-the-rules): only if ticked, and shortened |
| The same, and note 3 of its section 14 | The certificate warning, and whether going on is offered at all | [Section 6](#6-the-certificate-warning); [NC3 to NC5](#61-the-rules) |
| The same | What a person sees if the tab's own document is ever blocked | [NX2](#83-dangerous-sites): the blocker never stops it; the frame for a later protection is NX3 |
| [The address field](address-field.md#12-proposed-follow-ups), follow-up 7 | The wording of "This browser cannot open … addresses" (its rule S5) | [NM8](#41-the-rules): the sentence stands as it is, and a line uses it too |
| The same | The page that offers `http://` when `https://` does not answer | [Section 7](#7-the-page-that-asks-before-a-page-is-opened-without-encryption) |
| [The first-run screen](../first-run.md#17-proposed-follow-ups), follow-up 4 | The page that asks before a page is opened without encryption in Privacy first; how long an answer holds; which addresses are never asked about; that it is the same page | [NH2, NH4, NH5 and NH7](#71-the-rules); NH8 adds what the page must never offer |
| [Permission prompts](permission-prompts.md#18-proposed-follow-ups), follow-up 4 | What a page that was refused quietly looks like to the person | [Section 8.2](#82-what-gets-no-message): the browser adds nothing to the page |
| The same | Whether a report says that a question was refused | [NR4](#91-the-rules): only if ticked |
| The same | The line for protected video before phase 4 | [Section 4.2](#42-the-sentences) |
| [Settings](settings.md#17-proposed-follow-ups), follow-up 2, and its rule EB6 | The report that "Report a problem" opens, and where a problem with the browser itself is reported | [NR9](#91-the-rules), and the third drawing of [section 9.3](#93-the-report-page) |
| [Own requests](../own-requests.md#33-requests-the-person-asks-for), section 3.3 | To whom a report of a site goes: "The makers, or wherever #77 decides" | [NW4 and NW7](#101-the-rules): the browser sends it to nobody |
| [The blocker's lists](../blocker-lists.md#14-proposed-follow-ups), follow-up 11 | A report says which lists file was in use, by its date, if the person agrees | [NR4](#91-the-rules): a tick, not ticked in advance |
| The same, and its rule BQ5 | What the browser does about a dangerous site | [Section 8.3](#83-dangerous-sites) |

## 2. Words used here

| Word | Meaning |
| --- | --- |
| The line | One row under the toolbar, in which the browser says what it cannot do ([section 4](#4-the-line-under-the-toolbar)). The thin line that moves while a page loads is another thing: [section 8.1](#81-a-slow-page) calls it the moving line, and only there does "the line" stand for it. |
| A page of ours | A page that the browser itself shows in the place of a page that could not be loaded. The site button's specification calls its kind of connection "failed". |
| A warning | A page of ours that stands before a page and offers a choice: the certificate warning of section 6 and the page that asks of section 7. |
| The tab's own document | The page whose address is in the address field, as distinct from its pictures, scripts and frames. |
| The report | A text of a few lines that says that a site does not work, or that the browser has a problem. |
| The report page | The page of the browser on which a person makes a report. Its address is `about:report`, which is a proposal. |
| The public form | A form on the site that hosts the browser's source, in which anyone with an account there can post a report. It does not exist yet ([section 19](#19-proposed-follow-ups)). In this document its address is `https://code.example/browser/reports/new`, which is made up. |
| The public list | One file in the browser's repository that lists the sites known not to work, and why ([section 11](#11-the-public-list-of-sites)). It does not exist yet. |
| The copy | The part of the public list that a version of the browser carries inside it ([NL6](#111-the-rules)). |
| The makers | Whoever builds and publishes the browser, as in [the first-run screen](../first-run.md#2-words-used-here). |
| The host | In "the makers' host": the one computer name that own requests go to ([own requests](../own-requests.md#2-words-used-here)). It does not exist yet. A host in an address (`www.example.org`) is the other, ordinary sense, and the text says "the makers' host" where it means the first. |
| Site name | As in [the address field's specification](address-field.md#2-words-used-here): for `www.example.org` it is `example.org`. |
| The engine | The engine that loads and draws pages. |

Names such as `example.org`, `films.example`, `bank.example` and `code.example` belong to nobody. The version, the dates, the certificate and the rows of the list in the examples are made up.

## 3. Every case

The UX direction names four cases in its section 5.14. Taken apart, and with what the other specifications handed over, there are twenty-six. The table was printed by a small model of the rules, which was in `broken-site/model` with its output and is deleted (follow-up 20); so were the other tables and drawings that say so below. They are unit tests since issue #291 ([NT1](#15-tests)).

| # | What happens | What the person sees | Its first words | Section |
| --- | --- | --- | --- | --- |
| 1 | A page is handed protected video to play (before phase 4 of the roadmap) | A line under the toolbar | This browser cannot play protected video yet. | 4 |
| 2 | A page tries to set up a call, or asks to share the screen (before phase 5 of the roadmap, which is proposed) | A line under the toolbar | This browser cannot make calls yet. / This browser cannot share your screen yet. | 4 |
| 3 | The tab is sent to a PDF file | A line under the toolbar | This browser cannot show PDF files yet. | 4 |
| 4 | A site that the list in the browser names as refusing this browser by name | A line under the toolbar | mail.example turned this browser away when this version was made. | 4, 11 |
| 5 | A site refuses this browser by name, and the list does not name it | Nothing from the browser: it cannot tell (NM2). The person reports it from the site button | The site says that this browser is not supported | 4, 9 |
| 6 | The person types an address of a kind the browser cannot open | The Enter line of the address field | This browser cannot open `ftp` addresses. | 4 |
| 7 | A page sends the tab to such an address | A line under the toolbar; the tab stays on the page | This browser cannot open `mailto` addresses. | 4 |
| 8 | The name of the host cannot be looked up | A page of ours, once the engine tells this case from others (NP7); until then, the page of row 18 | example.org could not be found | 5 |
| 9 | The computer has no network | The same | This computer is not connected to a network | 5 |
| 10 | The host does not answer | The same | example.org did not answer | 5 |
| 11 | The connection breaks off while the page arrives | The same | The connection to example.org broke off | 5 |
| 12 | The site answers every request by pointing elsewhere | A page of ours | example.org kept sending this browser elsewhere | 5 |
| 13 | The site's answer cannot be read | A page of ours | The answer from example.org could not be read | 5 |
| 14 | The site answers with an error and sends no page | A page of ours, once the engine tells the window of such an answer (NP7); until then the tab shows the empty answer | example.org answered with an error and no page | 5 |
| 15 | The address names a port that browsers do not connect to | A page of ours | This address cannot be opened | 5 |
| 16 | A `file:` address names no file that can be read | A page of ours | This file could not be opened | 5 |
| 17 | The part of the browser that shows the page stops | A page of ours | This page stopped working | 5 |
| 18 | The load fails and the engine gives no reason that has a row above | A page of ours | This page could not be loaded | 5 |
| 19 | The site's certificate cannot be checked | A warning, with the way back first | This browser could not check that this is really example.org | 6 |
| 20 | A name typed without `https://` does not answer with encryption | The page that asks | example.org could not be reached with encryption | 7 |
| 21 | An `http:` address, where encryption is tried first, does not answer with encryption | The page that asks | example.org could not be reached with encryption | 7 |
| 22 | A page is slow to load | The reload button is a stop button, and a thin line under the toolbar moves | Stop | 8.1 |
| 23 | The blocker stops a request of the page | No message. The number on the site button, and the list behind "Show" | (the site button's words) | 8.2 |
| 24 | A page asks for something without a click, and is refused quietly | No message. A row in the site button's panel | (the words of permission prompts) | 8.2 |
| 25 | A dangerous site | Nothing: the browser has no protection of that kind yet, and says so where it is asked | (none yet) | 8.3 |
| 26 | The whole browser stops | At the next start, the question of #177. Not this document's | (the words of #177) | 8.2 |
| 27 | The connection is reset or closed while encryption is being set up, and again on the second try (NP9) | A page of ours; where row 20 or 21 applies, the page that asks | The connection to example.org was cut off | 5, 7 |

Three rules hold for every screen of this document.

**NV1. Plain words, and no code.** Every sentence says what happened in words that need no knowledge of networks. No sentence holds an error code or a name out of the engine. One page shows a number: where a site answered with a number and no page, the page says that the site's answer was that number, and what the number means where [section 5.3](#53-what-a-number-means) has a meaning for it (NP6). Error messages should, by one of the oldest rules of usable design, be "expressed in plain language (no error codes), precisely indicate the problem, and constructively suggest a solution".[1] The browser calls itself "this browser"; no sentence has a product's name, and none names another browser. No sentence calls a site or a choice "safe". None apologises, jokes, or blames the person. The model checks what a program can check in each of its 152 strings: words such as "safe", "secure" and "trusted", words of apology, the names of products and companies, an error code, a word written the way the engine writes its names, a number, an exclamation mark, and spellings that are not British. That no sentence jokes or blames is the author's reading, and nothing checks it.

**NV2. Every word is in the text module** that [item 14 of section 8 of the UX direction](../ux-direction.md#8-what-the-minimal-window-of-55-should-already-respect) asks for, under the names of [section 14](#14-every-word). A drawing in this document is made from those strings, so a word cannot stand in a drawing and be missing from the table.

**NV3. A sentence is shipped only while it is true.** Most of these screens need something that the engine does not yet tell the window ([section 16](#16-what-this-needs-from-the-engine-and-the-window)). Until it does, the screen that needs it is not shipped under these words: a page that says "example.org could not be found" when the engine has only said that a request failed would be a guess. What can be shipped first is the page of the kind "unknown", which claims nothing ([NP7](#51-the-rules)).

## 4. The line under the toolbar

### 4.1 The rules

**NM1. One sentence, in one form.** The line says "This browser cannot" and what, and ends with "yet" where the roadmap plans the thing. The sentence for protected video is the one the UX direction gives. Each sentence is whole without the page: it does not say "this site" or "this video", because the browser does not know what the page meant to do with the thing. One line has another form, because it is about a site and not about the browser: "mail.example turned this browser away when this version was made." (NM2).

**NM2. The line states a fact that the browser has, and never a guess.** It is shown when the engine reports that a page used something the browser lacks (NM7), when a page sends the tab to an address of a kind the browser cannot open (NM8), and for a site that the copy of the public list names as refusing this browser ([NL6](#111-the-rules)). What the copy knows is as old as the version, so that line says what was seen and when, "turned this browser away when this version was made", and not what the site does today. The browser does not read the text of a page, the title of a page or the number of an answer to guess that a site has turned it away. Section 5.14 of the UX direction says that a site that refuses the browser by name "gets the same line, with a way to report it". This document departs from that in two things: the line can be shown only for a site that is already known, and it carries no way to report, because a site that is known needs no report (NM9). For any other site, the way to report is the site button's "Site not working?", which is on every page from a site, and the report page has a choice for it ("The site says that this browser is not supported"). [Follow-up 10](#19-proposed-follow-ups) proposes that the UX direction say so.

**NM3. One row, under the toolbar, for one tab.** The line belongs to the tab whose page caused it and is shown while that tab is in front. It has a row of its own between the toolbar and the page, so it covers nothing, and the page is made one row shorter while it is shown. A sentence that does not fit wraps onto as many rows as it needs; it is never cut. In a window narrower than 480 logical pixels (issue #1106) the buttons stand under the sentence, and go on to another row where they do not fit beside each other. The line begins with an information icon, which carries no meaning and has no name; the line has no icon or colour that carries meaning, and no animation: it appears and goes in one step.

**NM4. One line at a time.** When more than one sentence applies to a document, the first of this order is shown: a site that refuses the browser, protected video, calls, sharing the screen, PDF files, and then the kinds of address, in the order in which the tab was sent to them. Closing it shows the next. One sentence is shown once for a document, however often the page tries.

**NM5. It stays until it is closed or the tab shows another document.** The line has no time limit: a person who reads slowly, or who was looking elsewhere, finds it still there.[2] It goes when the tab shows another document, of the same site or of another: the line is about what this document did, or about a link that was followed from it, and the next document brings it again only if it does the same, and not at all where the person closed it (NM6). It does not move focus when it appears ([NK6](#121-the-rules)), and a screen reader is told once ([NA3](#13-what-a-screen-reader-is-given)).

**NM6. Closed is closed, for that site, until the browser is closed.** When the person closes a line, the same sentence is not shown again on that site name in that kind of window until the browser is closed; the sentence for one kind of address is not the sentence for another. What was closed in a private window is forgotten when the last private window is closed, as every choice made in a private window is ([rule PA9 of permission prompts](permission-prompts.md#41-the-rules), [rule SW6 of the site button](site-button.md#71-the-rules)). What was closed is kept in memory and never written to the profile. A site that needs protected video on every page would otherwise bring the line back on every page, and being told again and again what one has already read is the nagging that [rule PG7 of permission prompts](permission-prompts.md#51-the-rules) guards against. Until the browser is closed is a judgement.

**NM7. Shown when a page needs the thing, not when it asks whether it is there.** Pages ask what a browser can do, often while they load and often for every visitor. Such a question shows nothing. The line is shown when a page is handed protected video to play; when a page tries to set up a call, or asks to share the screen, within five seconds of a click or a key press on it; and when the tab is sent to a PDF file. The five seconds are those of [rule PG2 of permission prompts](permission-prompts.md#51-the-rules), and the reason is the same: what a page does without the person having acted is not the person's wish. [Section 4.2](#42-the-sentences) has a row for each. That a browser lacks calls is found out by a page anyway; the line tells it to the person and to nobody else.

**NM8. A kind of address the browser cannot open.** The sentence of the address field's Enter line ([its section 4.2](address-field.md#42-the-enter-line-and-what-happens-with-no-match) and [its rule S5](address-field.md#51-the-rules)), "This browser cannot open `ftp` addresses.", stands as it is, with the kind of address in small letters however it was written. The address field shows it as its Enter line when the person types such an address. The line shows it when a page sends the tab to one, by a link or by itself, and the tab stays on the page it was on. A tab that had no page, because the link was opened in a new tab or another program handed the address over, shows the page that a new tab starts with, and the line; the same holds for a PDF file (NM7). A part of a page that asks for such an address is the page's matter and shows nothing. The sentence does not offer to hand the address to another program: the browser has no way to do that yet, and when it has, that is a change to this rule. Until then the line offers to copy the address (NM9).

**NM9. A button that closes, and no offer but one.** Every line has "Close". The line for a kind of address has a second button before it, "Copy the address", which puts the address that the tab was sent to on the clipboard of this computer, whole and as the page wrote it, and answers "Copied."; where the tab was sent to addresses of one kind more than once, it is the last of them: a person who pressed a link to an e-mail address wanted that address, and a message should "constructively suggest a solution".[1] No line has a "Learn more", a link, or a "Report": for the things the browser lacks, the makers already know, and for a site on the list, the report page would say that the site is known. The line never offers to tell a site that this browser is another one, which the roadmap rules out, and never suggests a browser to use instead. The line for a PDF file offers nothing more until the specification of downloads says what becomes of the file ([follow-up 18](#19-proposed-follow-ups)).

### 4.2 The sentences

| What the browser cannot do | The line reads | Its buttons | Shown when | Not shown when | In the roadmap |
| --- | --- | --- | --- | --- | --- |
| Play protected video | This browser cannot play protected video yet. | "Close" | The page was handed protected media to play | The page asked whether protected video is supported | phase 4 |
| Make calls | This browser cannot make calls yet. | "Close" | The page tried to set up a call within five seconds of a click or a key press on it | The page looked for the feature, or tried with no click or key press | phase 5 (proposed) |
| Share the screen | This browser cannot share your screen yet. | "Close" | The page asked to share the screen within five seconds of a click or a key press on it | The page looked for the feature, or asked with no click or key press | phase 5 (proposed) |
| Show PDF files | This browser cannot show PDF files yet. | "Close" | The tab was sent to a PDF file | A PDF file is offered as a download | not placed in a phase |
| Open a kind of address | This browser cannot open `mailto` addresses. | "Copy the address", "Close" | A page sends the tab to an address of that kind | A part of a page asks for such an address: that is the page's matter | not planned |
| Get into a site that refuses it by name | mail.example turned this browser away when this version was made. | "Close" | The list in the browser names the site, with the cause "refuses this browser" | The site is not on that list: the browser reads no page to guess | a privacy commitment: such sites are contacted and listed |
| The same, once the site has been written to | bank.example turned this browser away when this version was made. Its owners have been asked to stop. | "Close" | The row's state is "site contacted" |  |  |

Calls and sharing the screen are one phase of the roadmap and two sentences, because a person meets them as two buttons on a page. PDF files are among the things the roadmap has not yet placed in a phase; what becomes of the file itself (it is saved, or offered to be) is for the specification of downloads, which does not exist yet, and the sentence says only what the browser cannot do. The list will grow: a new row is a sentence in the same form, an event that shows need, and a line in the model.

The kinds of address:

| The address | The browser | The sentence |
| --- | --- | --- |
| `ftp://files.example/a.zip` | cannot open it | This browser cannot open `ftp` addresses. |
| `mailto:ana@example.org` | cannot open it | This browser cannot open `mailto` addresses. |
| `TEL:112` | cannot open it | This browser cannot open `tel` addresses. |
| `magnet:?xt=urn:btih:abc` | cannot open it | This browser cannot open `magnet` addresses. |
| `view-source:https://example.org/` | cannot open it | This browser cannot open `view-source` addresses. |
| `steam://run/440` | cannot open it | This browser cannot open `steam` addresses. |
| `https://example.org/` | has another rule for it |  |
| `about:settings` | has another rule for it |  |
| `javascript:alert(1)` | has another rule for it |  |
| `example.org` | has another rule for it |  |
| `localhost:8080` | has another rule for it |  |

Rule S5 names eleven kinds and "any other `scheme://`"; the model has the same. An address that begins with `javascript:` has its own sentence in the address field (its rule S3).

### 4.3 Lines, worked

| # | Site | What happens | The line |
| --- | --- | --- | --- |
| 1 | `films.example` | A page asks whether protected video is supported, and plays nothing | none |
| 2 | `films.example` | The page is handed protected video to play | This browser cannot play protected video yet. |
| 3 | `films.example` | The same, after the person closed the line on this site earlier | none |
| 4 | `other.example` | Another site does the same | This browser cannot play protected video yet. |
| 5 | `meet.example` | A page looks for the call feature while it loads, with no click | none |
| 6 | `meet.example` | The person presses "Join", and the page tries to set up a call | This browser cannot make calls yet. |
| 7 | `meet.example` | Then the person presses "Share screen" | This browser cannot make calls yet. |
| 8 | `meet.example` | The person closes the line | This browser cannot share your screen yet. |
| 9 | `docs.example` | The person clicks a link to a PDF file | This browser cannot show PDF files yet. |
| 10 | `www.mail.example` | A page of a site that the list names as refusing this browser | mail.example turned this browser away when this version was made. |
| 11 | `bank.example` | A site on the list, written to, that also needs protected video | bank.example turned this browser away when this version was made. Its owners have been asked to stop. |
| 12 | `shop.example` | A site whose row in the list is fixed | none |
| 13 | `video.example` | A site on the list for another cause than refusing | none |
| 14 | `example.org` | The person clicks a link to an e-mail address | This browser cannot open `mailto` addresses. |
| 15 | `example.org` | The person closes that line, and clicks a link to a telephone number | This browser cannot open `tel` addresses. |
| 16 | `example.org` | The person clicks a link to another site | none |

The model fails if a row shows another line than the one written beside it in its examples; if a document that causes every line does not get them in the order of NM4, each once; if a question about support brings a line; if closing one line closes another, closes it on another site or in the other kind of window, or outlives the last private window; or if a site gets the line for refusing the browser although the list does not name it for that cause.

### 4.4 The line, drawn

A line of one row; one that wraps; and the line for a kind of address.

```text
+------------------------------------------------------------------------------+
| This browser cannot play protected video yet.                      [ Close ] |
+------------------------------------------------------------------------------+

+------------------------------------------------------------------------------+
| bank.example turned this browser away when this version was made.  [ Close ] |
| Its owners have been asked to stop.                                          |
+------------------------------------------------------------------------------+

+------------------------------------------------------------------------------+
| This browser cannot open `mailto` addresses.  [ Copy the address ] [ Close ] |
+------------------------------------------------------------------------------+
```

### 4.5 Beside the other browsers

No browser was run for this document. What others do is taken from their makers' pages, read on 11 December 2026, and from [the record of what was seen](observations.md) on 10 December 2026 where the text says "(seen)".

| Question | What others say | Ours |
| --- | --- | --- |
| Do sites turn browsers away by name? | Vivaldi's makers wrote in December 2019 that their browser "is frequently blocked, shown alternate (incorrect) versions of a website or spurious warnings are displayed, based solely on the User Agent", and that they "often encounter websites that block the exact string “Vivaldi”, with no contact or warning to us".[4] | Expected, and the roadmap commits to contacting and listing such sites |
| What do people conclude? | "When this happens and error messages are displayed, or intentionally invalid copies of the website are sent our way, users typically assume Vivaldi has an issue".[4] | The line says who refuses whom, for a site that is known (NM2) |
| What did that maker do about it? | It announced a change: "For the next release of Vivaldi, we have decided to try something different." and "Every other site will get a User Agent that appears to be identical to Chrome."[4] | The browser names its engine and itself, and keeps one compatibility token for Firefox ([the note on the user agent](../user-agent.md#4-the-choice)). No line and no button offers to tell a site that this is another browser (NM9). The token is a claim of compatibility, and that note says what it costs: a site that reads only the Firefox token sees Firefox |
| Does it happen to this browser? | The project measured it on its 200 target sites. With a user agent that names the engine and drops the Firefox token, three of the 171 sites that loaded refused the browser or sent it to a check, `kohls.com`, `nba.com` and `expedia.com`; with the token, none of the 171 differed ([the note on the user agent](../user-agent.md#3-what-the-target-sites-do), sections 3.2 and 3.3) | With the token kept, those three load today. The line of NM2 and the rows of section 11 are for the sites that refuse the browser all the same, and for the day the token goes, which that note calls the owner's to change |

## 5. A page that could not be loaded

### 5.1 The rules

**NP1. Never a blank, and never the engine's words alone.** When the tab's own document cannot be shown, the browser shows a page of its own in its place. Item 8 of [section 8 of the UX direction](../ux-direction.md#8-what-the-minimal-window-of-55-should-already-respect) asks for it: a failed load shows "a readable page of ours with the reason" and "Try again". Today the engine draws a page of its own with one sentence in the engine's words ([section 16](#16-what-this-needs-from-the-engine-and-the-window)).

**NP2. Four parts, in one order.** A heading that names the trouble and, where there is one, the host. What happened, in one or two sentences. What to try, in one or two. Then the buttons, of which "Try again" is the first. The heading is not "Error": it is the one thing a person reads, so it carries the fact.

**NP3. "Try again" asks for the same address again,** as Reload does. What Reload does with an address that was asked for by sending a form is not specified anywhere yet; "Try again" does the same, whatever that is ([follow-up 15](#19-proposed-follow-ups)). The button is left out where trying again cannot help: an address on a port that browsers do not connect to will fail the same way every time.

**NP4. "Report this site" stands wherever a site was asked for and the fault may be the browser's,** and the sentence beside it says when to use it: when the site opens in another browser on the same computer. That is nine of the twelve pages. The three without it are a computer with no network, a port that browsers do not connect to, and a file on the computer: none of them is about a site. A first draft also left the button off the pages for a name that cannot be found, a host that does not answer and a connection that broke off, as seldom the browser's fault. But an engine this young will fail at exactly those steps, the site button's "Site not working?" is not there on a page of ours (NP8), and a person would have had no way to report the commonest failures. Pressing the button opens the report page and sends nothing ([NR1](#91-the-rules)).

**NP5. The engine's own words are behind "Details".** They are for the person who wants them and for a report. The button is shown only when the engine said something that is more than spaces. The words are shown as one line, with each address in them shortened (NR7), as plain text that can be selected, and are never made into a link. They are not part of any sentence of the page. On the certificate warning they stand under "More" in the same way (NC3).

**NP6. A number only where the site sent nothing else.** When a site answers with an error and a page of its own, the site's page is shown: it is the site's answer. When it answers with an error and no page at all, the person would see a blank, so the browser shows the page "empty" with the number and, for the numbers of [section 5.3](#53-what-a-number-means), what it means. A site that turns away a browser it does not know often answers in just this way, so this page has the report button.

**NP7. The kind comes from the engine.** [Section 5.4](#54-what-the-engine-says-today) says which page each of the engine's errors becomes today. The engine reports most failed connections as one error with a text of its HTTP library and no kind, so a name that was not found, a computer with no network, a refusal and a connection that broke off cannot be told apart yet. Until they can, that error becomes the page "unknown", which says that the browser could not tell why, and the pages "name", "offline", "connect" and "cut" wait (NV3): the heading of each would be false in the other three cases. The page "empty" waits too, for the number of an answer that came with no page ([section 16](#16-what-this-needs-from-the-engine-and-the-window)); until then the tab shows what the site sent, which is an empty page, and NP1 is not met for that one case. Two of the engine's errors look as if they had a page and have none: the engine raises `RedirectError` for one request that was sent elsewhere and may not follow, not for a site that points in circles, and `LocalDirectoryError` for a folder of this computer that it does not list. Both become the page "unknown". So does a failure with no row. While the page "unknown" stands in for a computer with no network, it has the button "Report this site", which the page for that case would not have (NP4); its sentence asks the person to check the address and the network first.

**NP8. The page is the browser's, and says so by where it stands.** The address field keeps the address that failed, so that the person can see and correct it (the table of pages that are not from a site, in [section 3.2 of the address field](address-field.md#32-the-rules)). The site button has its plain form ([its rule SB5](site-button.md#32-the-rules)), and its panel says "This page could not be loaded." ([its section 4.2](site-button.md#42-the-words-about-the-connection)). The panel leaves "Site not working?" out on a page of ours ([its section 5.6](site-button.md#56-site-not-working)), which is why the page has a button of its own (NP4). Showing the page sends nothing. A page from a site cannot bring this page up over another address, cannot press its buttons, and cannot read it. Back and Forward work as on any page. The address that failed is not written into the history of visited pages: nothing was visited.

**NP9. A connection that is cut off while encryption is being set up is tried once more.** When the other end resets or closes a secure connection before the encryption is set up, the engine tries once more, at once, on a new connection, with the same settings. No byte of the request has been sent by then, so this is done for every kind of request, a form included. It is not done after a certificate that cannot be checked, after a wait that ran out, after a refused connection, or once anything of the request may have gone out. Nothing about the second try is weaker than the first, and it never goes without encryption. Some sites reset a share of their connections ([W4 of the research plan](../research-plan.md#74-what-a-walk-through-the-window-showed)); with the second try the certificate, or the page, is usually reached. If both tries are cut off, the page "handshake" says so. After a name typed without a scheme, or an `http:` address in Privacy first, it is the page that asks, with a sentence that says that the connection was cut off and not that the site may have no encryption; its buttons are the same as for no answer (NH7).

### 5.2 The pages

| Kind | Heading | What happened | What to try | Buttons |
| --- | --- | --- | --- | --- |
| name | example.org could not be found | The name example.org could not be looked up. It may be misspelt, or this computer may have no connection. | Check the address for typing mistakes, and check that this computer is connected to a network. If the site opens in another browser on this computer, report the site. | "Try again", "Report this site" |
| offline | This computer is not connected to a network | No network was found, so nothing could be loaded. | Connect to a network, then try again. | "Try again" |
| connect | example.org did not answer | This browser asked example.org for the page and got no answer. The site may be down, or something on the network may be in the way. | Try again in a little while. If the site opens in another browser on this computer, report the site. | "Try again", "Report this site" |
| cut | The connection to example.org broke off | The connection ended before the page had arrived. | Try again. If it keeps happening here and not in another browser, report the site. | "Try again", "Report this site" |
| handshake | The connection to example.org was cut off | The connection was cut off while encryption was being set up. | Try again. If it keeps happening here and not in another browser, report the site. | "Try again", "Report this site" |
| redirect | example.org kept sending this browser elsewhere | The site answered each request by pointing to another address, and never with a page. That is usually a fault of the site. | Try again later. If it keeps happening here and not in another browser, report the site. | "Try again", "Report this site" |
| unreadable | The answer from example.org could not be read | The site answered, but not in a form that this browser understands. The fault may be this browser's. | If the page opens in another browser, report the site. | "Try again", "Report this site" |
| empty | example.org answered with an error and no page | The site's answer was the number 404, which means that there is no page at this address, and it sent nothing to show. | Check the address. If the page opens in another browser, report the site: some sites turn away browsers they do not know. | "Try again", "Report this site" |
| port | This address cannot be opened | The address has :25 after the name of the site. That is a port number which browsers do not connect to, because it is used for other things than web pages. | Check the address. | none |
| file | This file could not be opened | There is no file with this name in this folder, or this browser is not allowed to read it. | Check the name of the file and of the folder. | "Try again" |
| crash | This page stopped working | The part of the browser that was showing this page has stopped. The fault is this browser's. | Try again. If it happens again on this page, report the site. | "Try again", "Report this site" |
| unknown | This page could not be loaded | This browser could not tell why. | Check the address, and check that this computer is connected to a network. Then try again. If it keeps happening here and not in another browser, report the site. | "Try again", "Report this site" |

The host is shown by the address field's rules D5 and D6, so a name in another script, or one that fails the look-alike check, is drawn here as it is drawn there. The model fails if a page lacks one of its three texts; if its buttons are not the ones written for its kind in the examples, with "Try again" first where it is offered; if a page speaks of a report and has no button for it, or has the button and no sentence that says when to use it; or if the drawing of a page does not hold its parts in their order, or shows the engine's words before "Details" is opened.

### 5.3 What a number means

| The site's answer | What happened reads |
| --- | --- |
| 403 | The site's answer was the number 403, which means that the site will not show this page to this browser or to you, and it sent nothing to show. |
| 404 | The site's answer was the number 404, which means that there is no page at this address, and it sent nothing to show. |
| 410 | The site's answer was the number 410, which means that the page has been taken away, and it sent nothing to show. |
| 429 | The site's answer was the number 429, which means that the site was asked too often, and it sent nothing to show. |
| 500 | The site's answer was the number 500, which means that something went wrong on the site's side, and it sent nothing to show. |
| 503 | The site's answer was the number 503, which means that something went wrong on the site's side, and it sent nothing to show. |
| 418 | The site's answer was the number 418, and it sent nothing to show. |

Five meanings and no more: four numbers have one of their own, and every number from 500 to 599 shares the fifth. They are the numbers a person is likely to meet with an empty answer. Any other number is shown without a meaning, as in the last row.

### 5.4 What the engine says today

| The engine's name for it | Becomes | Note |
| --- | --- | --- |
| `LoadCancelled` | no page | No page: the next load shows one |
| `SslValidation` | certificate warning | The warning of section 6, or the page that asks where NH6 says so; not a page of this section |
| `Crash` | the page "crash" |  |
| `UnsupportedScheme` | line | The line of section 4, with the kind of address; the tab stays on the page it was on |
| `CorsGeneral` | the page "unknown" | Belongs to a part of a page |
| `CrossOriginResponse` | the page "unknown" | Belongs to a part of a page |
| `CorsCredentials` | the page "unknown" | Belongs to a part of a page |
| `CorsAllowMethods` | the page "unknown" | Belongs to a part of a page |
| `CorsAllowHeaders` | the page "unknown" | Belongs to a part of a page |
| `CorsMethod` | the page "unknown" | Belongs to a part of a page |
| `CorsAuthorization` | the page "unknown" | Belongs to a part of a page |
| `CorsHeaders` | the page "unknown" | Belongs to a part of a page |
| `ConnectionFailure` | the page "unknown" | The engine uses it where the body of a request could not be sent |
| `RedirectError` | the page "unknown" | The engine uses it for one request that was sent elsewhere and may not follow, which is no fault that a page of ours can name |
| `TooManyRedirects` | the page "redirect" |  |
| `TooManyInFlightKeepAliveRequests` | the page "unknown" | Belongs to a part of a page |
| `InvalidMethod` | the page "unknown" |  |
| `ResourceLoadError` | the page "unknown" | A text and no kind: a file that is missing, an address that cannot be read. "file" for a `file:` address |
| `ContentSecurityPolicy` | the page "unknown" | A rule that a page set forbade the load; which page, the engine does not say |
| `Nosniff` | the page "unreadable" |  |
| `MimeType` | the page "unreadable" |  |
| `SubresourceIntegrity` | the page "unknown" | Belongs to a part of a page |
| `MixedContent` | the page "unknown" | Belongs to a part of a page |
| `CacheError` | the page "unknown" |  |
| `InvalidPort` | the page "port" |  |
| `WebsocketConnectionFailure` | the page "unknown" | Belongs to a part of a page |
| `LocalDirectoryError` | the page "unknown" | A folder of this computer was asked for, and the engine does not list folders as it is set |
| `PartialResponseToNonRangeRequestError` | the page "unreadable" |  |
| `ProtocolHandlerSubstitutionError` | the page "unknown" |  |
| `BlobURLStoreError` | the page "unknown" |  |
| `HttpError` | the page "unknown" | A text of the HTTP library and no kind: a name that was not found, a refusal, a wait that ran out and a connection that broke off all arrive like this. The pages "name", "offline", "connect" and "cut" wait for the engine to tell them apart, and the page "empty" waits for it to tell the window of an answer with nothing in it |
| `DecompressionError` | the page "unreadable" |  |
| `HandshakeCutOff` | the page "handshake" | The connection was cut off during both tries of NP9. The page that asks takes its place where NH7 says so |
| `BrokenOff` | the page "unknown" | The answer ended before its body did. It has begun by then, so the tab keeps what arrived of its document and shows no page of ours |

The names are the members of `NetworkError` in `components/shared/net/lib.rs`, read on `dev` at commit `1109a329f3` on 11 December 2026. Where that file is there, the model reads it and fails if the table and the engine's list differ, so a new kind of error in the engine cannot be forgotten here; it also fails if an error becomes another page than the one written for it in the examples. Twelve rows are errors that, by what they are, belong to a part of a page and not to the tab's own document; they are in the table so that it is whole. That they never arise for the tab's own document was not tried. Where a page would have to guess, the error becomes "unknown": that a rule set by a page forbade the load (`ContentSecurityPolicy`) is such a case, since the engine does not say whose rule it was.

### 5.5 A page, drawn

```text
+------------------------------------------------------------------------------+
| The answer from example.org could not be read                                |
|                                                                              |
| The site answered, but not in a form that this browser understands. The      |
| fault may be this browser's.                                                 |
| If the page opens in another browser, report the site.                       |
|                                                                              |
| [ Try again ]   [ Report this site ]   [ Details ]                           |
+------------------------------------------------------------------------------+

+------------------------------------------------------------------------------+
| The answer from example.org could not be read                                |
|                                                                              |
| The site answered, but not in a form that this browser understands. The      |
| fault may be this browser's.                                                 |
| If the page opens in another browser, report the site.                       |
|                                                                              |
| [ Try again ]   [ Report this site ]   [ Details ]                           |
|   What the browser's engine reported, in its own words:                      |
|   Decompression error                                                        |
+------------------------------------------------------------------------------+

+------------------------------------------------------------------------------+
| This address cannot be opened                                                |
|                                                                              |
| The address has :25 after the name of the site. That is a port number which  |
| browsers do not connect to, because it is used for other things than web     |
| pages.                                                                       |
| Check the address.                                                           |
+------------------------------------------------------------------------------+
```

The second drawing is the same page after "Details" was pressed. The third is the page for a port that browsers do not connect to, which has no button.

The window draws these parts in a column in the middle of the page (issue #552). Over the heading stands an icon of the window's own: a circle with an exclamation mark on a page for a load that failed, a triangle on a warning. "What to try" is in the quieter colour (not in high contrast), and "Try again" carries the icon of Reload. The icons say nothing that the words do not, and have no name for an assistive tool.

### 5.6 Beside the other browsers

| Question | What others say | Ours |
| --- | --- | --- |
| What does a person try first? | Chrome's help begins with the address and the connection: "Make sure that the website address doesn’t have any mistakes in the URL." and "If the issue affects multiple websites, check your internet connection."[14] | The same two, in the sentence of the page "name" |
| Is the reason given in words? | The rule that error messages use plain language and no codes is Nielsen's ninth.[1] | NV1, NP5 |

## 6. The certificate warning

### 6.1 The rules

**NC1. Three parts above the buttons.** What happened: the site's certificate could not be checked, so this may be another computer standing in for the site, or the site may be set up wrongly. The reason, where the engine gives one (NC6). And "Nothing of yours has been sent to it.": no page was asked for, no cookie and no form went out. The heading says what the browser could not do, "This browser could not check that this is really example.org", and not that the site is dangerous, which the browser does not know.

**NC2. The way back is first, and has focus.** The buttons are "Go back", "Try again" and "More", in that order, and focus is on "Go back" when the page appears. [Section 5.12 of the UX direction](../ux-direction.md#512-updates-and-attention) asks for "the safe choice first". "Go back" returns to the page the tab was on; in a tab with no earlier page it shows the new tab page.

**NC3. Going on is behind "More", and is the last thing there.** The warning as it opens has no button that goes on. "More" opens, in this order: what the certificate says about itself; the engine's own words, where it gave any (NP5); a sentence that says when to report, and "Report this site"; a sentence that says what going on means and how long the choice holds; and the button "Open example.org anyway". Pressing Enter on a warning that has just appeared goes back.

**NC4. No way past for a site that has asked always to be reached with encryption.** A site can tell browsers never to open it without encryption that can be checked, and a list of such sites comes with the engine. For such a host the button is not there, and a sentence says why: "example.org has told browsers never to open it without a certificate that can be checked, so there is no way past this page." The standard for that mechanism says that "the user should not be presented with a dialog giving her the option to proceed", and that a site which uses it has chosen what the standard calls "no user recourse".[10] The same holds on every other route to such a host: the page of section 7 is never shown for it ([NH8](#71-the-rules)).

**NC5. What going on does.** The browser accepts this certificate, for this host, until the browser is closed; if the choice was made in a private window, until the last private window is closed, and the sentence above the button says which. The choice is kept in memory and never written to the profile; ordinary and private windows keep theirs apart. The page then loads with the kind of connection that the site button calls "unverified": the button shows "Not secure", its panel says "You chose to go on. This site may not be the one its address names.", and "Stop trusting this certificate" takes the choice back ([its rules SC2 and SC8](site-button.md#41-the-rules)). Another certificate for the same host brings the warning again. The site button's rule SC1 lets an `https:` address be taken as checked "only as long as the browser offers no way past a certificate warning". With this rule the browser offers one, so the window has to know for which hosts an exception holds ([section 16](#16-what-this-needs-from-the-engine-and-the-window), [follow-up 5](#19-proposed-follow-ups)).

**NC6. The reason, by kind.** Four kinds have a sentence: the dates, the name, a certificate that the site issued to itself, and an issuer that the computer does not know. Where a certificate has more than one fault, the first of that order is the one shown. The dates come first because a clock that is wrong is a common cause and one the person can mend, and for the same reason their sentence shows the computer's own date. Any other failure reads "Its certificate was refused." "Report this site" is offered because the fault can be the browser's: which issuers are known depends on the system and on the build ([own requests](../own-requests.md#36-requests-the-system-makes-for-the-browser), section 3.6).

**NC7. Only for the tab's own document.** A picture, a script or a frame whose certificate cannot be checked is not loaded, and no warning is shown for it: a warning in the middle of a page that otherwise loaded could be accepted without the person knowing for what.

**NC8. No setting turns the warning off.** The engine can be started with certificate checking switched off, for tests. Nothing that is handed to people as the browser starts that way, and the site button would show "Not secure" on every page if it did (its rule SC2).

### 6.2 Warnings, worked

| # | Host | The site has asked always to be reached with encryption | Window | The reason reads | Last under "More" |
| --- | --- | --- | --- | --- | --- |
| 1 | `example.org` | no | ordinary | Its certificate is not valid today: it runs from 3 March 2026 to 3 June 2026. This computer's clock says that today is 11 December 2026. If that is wrong, set the clock and try again. | The button "Open example.org anyway", which holds until you close the browser |
| 2 | `example.org` | no | ordinary | Its certificate was issued for another name: other.example. | The button "Open example.org anyway", which holds until you close the browser |
| 3 | `router.home.arpa` | no | ordinary | Its certificate was issued by the site itself, so nobody vouches for it. | The button "Open router.home.arpa anyway", which holds until you close the browser |
| 4 | `example.org` | no | private | Its certificate was issued by someone this computer does not know: Corporate Filter CA. | The button "Open example.org anyway", which holds until the last private window is closed |
| 5 | `example.org` | no | ordinary | Its certificate was refused. | The button "Open example.org anyway", which holds until you close the browser |
| 6 | `bank.example` | yes | ordinary | Its certificate was issued by someone this computer does not know: Corporate Filter CA. | No button: there is no way past |
| 7 | `bank.example` | yes | private | Its certificate is not valid today: it runs from 3 March 2026 to 3 June 2026. This computer's clock says that today is 11 December 2026. If that is wrong, set the clock and try again. | No button: there is no way past |

384 warnings were worked for the rules under the table.

The model builds 384 warnings: each of the five reasons, for an ordinary site and for one that has asked always to be reached with encryption, closed and with "More" open, for three hosts, with and without the certificate's own fields and the engine's words, and for a site that issued its own certificate with the site as the issuer too, in both kinds of window. For each it compares the heading, the three parts, the buttons and everything under "More", in their order, with what is written in its examples, and reads the drawing back. It fails if the way back is not first or does not have focus; if the button to go on is anywhere but last under an open "More"; if it is there at all for a site of NC4, in the list of buttons or in the drawing; or if the sentence that there is no way past is missing there.

### 6.3 The warning, drawn

As it opens; with "More" open; and for a site of NC4.

```text
+------------------------------------------------------------------------------+
| This browser could not check that this is really example.org                 |
|                                                                              |
| A site proves who it is with a certificate. The one that arrived could not   |
| be checked, so this may be another computer standing in for example.org, or  |
| the site may be set up wrongly.                                              |
| Its certificate is not valid today: it runs from 3 March 2026 to 3 June      |
| 2026. This computer's clock says that today is 11 December 2026. If that is  |
| wrong, set the clock and try again.                                          |
| Nothing of yours has been sent to it.                                        |
|                                                                              |
| [ Go back ]   [ Try again ]   [ More ]                                       |
+------------------------------------------------------------------------------+

+------------------------------------------------------------------------------+
| This browser could not check that this is really example.org                 |
|                                                                              |
| A site proves who it is with a certificate. The one that arrived could not   |
| be checked, so this may be another computer standing in for example.org, or  |
| the site may be set up wrongly.                                              |
| Its certificate is not valid today: it runs from 3 March 2026 to 3 June      |
| 2026. This computer's clock says that today is 11 December 2026. If that is  |
| wrong, set the clock and try again.                                          |
| Nothing of yours has been sent to it.                                        |
|                                                                              |
| [ Go back ]   [ Try again ]   [ More ]                                       |
|   The certificate that arrived: issued to example.org, www.example.org, by   |
|   Example Trust Services, valid from 3 March 2026 to 3 June 2026.            |
|   If example.org opens without a warning in another browser on this          |
|   computer, report the site.                                                 |
|   [ Report this site ]                                                       |
|   If you go on, this browser accepts this certificate for example.org until  |
|   you close the browser. Whoever is standing in for the site could read and  |
|   change what you send and receive, passwords included.                      |
|   [ Open example.org anyway ]                                                |
+------------------------------------------------------------------------------+

+------------------------------------------------------------------------------+
| This browser could not check that this is really bank.example                |
|                                                                              |
| A site proves who it is with a certificate. The one that arrived could not   |
| be checked, so this may be another computer standing in for bank.example, or |
| the site may be set up wrongly.                                              |
| Its certificate was issued by someone this computer does not know: Corporate |
| Filter CA.                                                                   |
| Nothing of yours has been sent to it.                                        |
|                                                                              |
| [ Go back ]   [ Try again ]   [ More ]                                       |
|   The certificate that arrived: issued to bank.example, by Corporate Filter  |
|   CA, valid from 3 March 2026 to 3 June 2026.                                |
|   If bank.example opens without a warning in another browser on this         |
|   computer, report the site.                                                 |
|   [ Report this site ]                                                       |
|   bank.example has told browsers never to open it without a certificate that |
|   can be checked, so there is no way past this page.                         |
+------------------------------------------------------------------------------+
```

### 6.4 Why going on is offered

Note 3 of [section 14 of the site button's specification](site-button.md#14-for-the-owner) leaves to this document whether a person may go on past a certificate warning at all, and says what each answer costs: "The safer answer is no; its cost is that a device at home with a certificate of its own making could then be reached only without encryption." This document decides that going on is offered, within NC3 to NC5. The reasons, which are judgements:

- **The other way out is worse.** A router, a printer or a storage box at home shows a certificate that it issued to itself. With no way past, the person's only route to it is `http:`, where nothing is encrypted at all. Mozilla's help says of such certificates that they "make your data safe from eavesdroppers, but say nothing about who the recipient of the data is", and that this "is common for intranet websites that aren't available publicly, and you may bypass the warning for such sites".[9]
- **Where it matters most, there is no way past.** The sites that have asked always to be reached with encryption are the ones NC4 closes, by their own wish.[10]
- **The choice is small and ends by itself.** One host, one certificate, until the browser is closed or, in a private window, until the last private window is closed, and visible on the site button the whole time.
- **A browser that many sites do not yet work in should not add dead ends of its own.** A person who cannot reach a device they own will use another browser for it, and may not come back.

Firefox's help says that the choice may be there: "On sites where the certificate cannot be validated, you might be given the option to add an exception."[9] Its help adds the warning that this document's sentences try to carry: "An invalid certificate can be an indication of a web page that will defraud you or steal your identity."[9]

The decision can be turned round. What goes with the button: the sentence above it, so two strings; NC5; the site button's kind "unverified" and its "Stop trusting this certificate"; the rows of sections 12.2 and 12.3 that reach the button; the second half of test NT5; and a row of section 17. The page keeps "Go back", "Try again" and "More". [Section 18](#18-for-the-owner-and-for-the-legal-counsel) tells the owner.

## 7. The page that asks before a page is opened without encryption

### 7.1 The rules

**NH1. An address that says `https:` never ends without encryption.** If nothing answers, the person gets a page of section 5. If the certificate cannot be checked, they get the warning of section 6. Neither offers `http:`.

**NH2. For a public host, nothing is opened without encryption unless the address says `http:` and the setting leaves such addresses alone, or the person agrees.** Two cases bring the page that asks. A name typed without a scheme, to which the address field adds `https://` ([its rule S8](address-field.md#51-the-rules)), does not answer with encryption: the field "never falls back to `http://` by itself", in either protection mode. And an address that begins with `http:`, typed, in a link or in a bookmark, where `connections.https_only` is on, which is its value in Privacy first ([the first-run screen](../first-run.md#71-what-each-mode-sets), section 7.1): the browser tries the same host with encryption first, and asks if that fails. The try is given ten seconds, and a host that has not answered by then counts as not answering. Ten seconds is a judgement; it is the time that Nielsen gives as "about the limit for keeping the user's attention".[3] A numeric address is the exception to "typed without a scheme": row a of rule S8 loads every numeric address with `http://`, a public one too, so it arrives here as an `http:` address, and in User-friendly it is opened as that rule writes it, with no question (NH3). [Follow-up 7](#19-proposed-follow-ups) puts that to the address field.

**NH3. Where the setting is off, an `http:` address is loaded as it is written,** and marked "Not secure" by the site button. That is User-friendly, as the first-run screen sets it. Where the try with encryption is made and answers, the page is loaded with encryption, and the address field shows `https:`. A site of NH8 is the exception in both modes.

**NH4. An answer is for one host, in one kind of window, until the browser is closed.** Pressing "Open http://example.org without encryption" loads the page and is remembered for that host: not for the other hosts of its site, and not in private windows if it was given in an ordinary one. An answer given in a private window ends when the last private window is closed, and the last sentence above the buttons says which of the two holds. It is kept in memory and never written to the profile. While it holds, the browser makes no try with encryption for that host: a try that fails would cost the person a wait on every page. A site of NH8 is the exception: no answer holds for it, and the try is always made. Firefox's mode of the same kind can remember an exception "temporarily for a single browsing session, or permanently";[11] this document takes the first only, so that there is no list to keep and to explain. Whether a list that lasts is wanted is a question for the usability test ([follow-up 14](#19-proposed-follow-ups)).

**NH5. The computer itself and the local network are never asked about.** [Section 7.3](#73-hosts-that-are-never-asked-about) lists them: `localhost` and its neighbours; numeric addresses of the ranges kept for private networks; a name of one word; and names that end in `.local`, `.internal`, `.test` or `.home.arpa`. They are taken from rows a, c and e of rule S8 of the address field, which loads such hosts with `http://` because they seldom have a certificate, and narrowed to what cannot be a public site: that rule loads every numeric address so, and a single word only when a `/` or a port follows it. An `http:` address to one of them is loaded as written whatever the setting, and marked "Not secure", unless the host itself has asked always to be reached with encryption (NH8). Chrome's makers draw a line of the same kind, between "public sites" and "private sites, such as local IP addresses like 192.168.0.1, single-label hostnames, and shortlinks like intranet/", and give the reason: "HTTP on private sites can only be abused by an attacker also on your local network".[12] Their examples are numeric addresses and names of one word; the endings are rule S8's. That is a smaller risk and not none, and [section 20](#20-assumptions-and-limits) says so.

**NH6. A certificate that cannot be checked brings the warning when the person asked for encryption, and this page when they did not.** After a name typed without a scheme, the browser was asked for a site and met one whose identity it cannot check: that is the warning of section 6. After an `http:` address, the person asked for no encryption; the try was the browser's own idea, so its failure, of whatever kind, leads to the page that asks, which says what the try met. A site of NH8 is the exception.

**NH7. One page, which says what was tried and why the person is asked.** Its sentences: what the try met (no answer, a connection that was cut off while encryption was being set up (NP9), or a certificate that cannot be checked); why the browser tried ("You typed no http:// or https://, so this browser tried encryption first." or "You are asked because this browser is set to try encryption first."); and what going on means. The buttons are "Go back", which has focus, "Try again", and the button that names the address it will open. The last sentence above the buttons says how long the answer holds, so that it is read before the button it is about, as on the certificate warning (NC5). Under the buttons stands a sentence that says when to report, with "Report this site": the fault can be the browser's, since a site whose way of encrypting the engine cannot follow looks from here like a site with none. The page says that someone on the network may be blocking encryption. That sentence is the author's; what Chrome's makers describe is the danger of the link that does not use encryption, where "an attacker can hijack the navigation".[12]

**NH8. A site that has asked always to be reached with encryption is never offered without it.** For a host of NC4, every address is asked for with encryption, whatever was typed, whatever the setting, and whatever the person agreed to before the site asked. If nothing answers, the person gets a page of section 5; if the certificate cannot be checked, the warning of section 6 without its last button. The page that asks is never shown for such a host. Without this rule the page of this section would undo NC4: it would offer `http://bank.example` on the very failure that NC4 does not let a person pass.

**NH9. A form is not sent until the person has agreed.** If the address was asked for by sending a form, nothing of the form goes out without encryption while the page that asks is shown. After "Open … without encryption" it is sent once.

**NH10. The page that asks is about the tab's own document.** This section is about the address that the tab itself is sent to, as NC7 is for certificates. A part of a page, such as a picture, a script or a frame, brings no question. On a page that came with encryption, a part asked for without it is the engine's matter under the web's rule for mixed content, and the person is told nothing ([section 8.2](#82-what-gets-no-message)). On a page that the person agreed to open without encryption, or that was opened as its address was written, the parts are loaded as the page asks for them, from whatever host: the person has been told that anyone on the network between can read and change that page, and whoever can change the page can change what it asks for, so a question about each part would be a question that nobody could answer. The answer itself stays what NH4 says: a link from that page to another host without encryption asks again. That the parts are not asked about is a judgement.

### 7.2 Worked

| # | How the address arrived | Host | `connections.https_only` | The site has asked always to be reached with encryption | The try with encryption meets | Agreed for, in this kind of window | What happens |
| --- | --- | --- | --- | --- | --- | --- | --- |
| 1 | typed with no scheme | `example.org` | off | no | an answer | nobody | loaded with encryption |
| 2 | typed with no scheme | `example.org` | off | no | no answer | nobody | the page that asks |
| 3 | typed with no scheme | `example.org` | off | no | a certificate that cannot be checked | nobody | the certificate warning |
| 4 | typed with no scheme | `example.org` | off | no | none is made | `example.org` | loaded without encryption (the person agreed earlier) |
| 5 | typed with no scheme | `example.org` | off | no | no answer | `example.net`, `www.example.org` | the page that asks |
| 6 | `https:` in the address | `example.org` | on | no | no answer | `example.org` | a page that says it could not be loaded |
| 7 | `https:` in the address | `example.org` | off | no | a certificate that cannot be checked | nobody | the certificate warning |
| 8 | `http:` in the address | `example.org` | off | no | none is made | nobody | loaded without encryption |
| 9 | `http:` in the address | `example.org` | on | no | an answer | nobody | loaded with encryption |
| 10 | `http:` in the address | `example.org` | on | no | no answer | nobody | the page that asks |
| 11 | `http:` in the address | `example.org` | on | no | a certificate that cannot be checked | nobody | the page that asks |
| 12 | `http:` in the address | `example.org` | on | no | none is made | `example.org` | loaded without encryption (the person agreed earlier) |
| 13 | `http:` in the address | `localhost` | on | no | none is made | nobody | loaded without encryption (never asked about: this computer) |
| 14 | `http:` in the address | `192.168.1.1` | on | no | none is made | nobody | loaded without encryption (never asked about: the local network) |
| 15 | `http:` in the address | `printer` | on | no | none is made | nobody | loaded without encryption (never asked about: the local network) |
| 16 | `http:` in the address | `203.0.113.7` | on | no | no answer | nobody | the page that asks |
| 17 | `http:` in the address | `203.0.113.7` | off | no | none is made | nobody | loaded without encryption |
| 18 | `http:` in the address | `bank.example` | off | yes | an answer | nobody | loaded with encryption |
| 19 | `http:` in the address | `bank.example` | off | yes | no answer | nobody | a page that says it could not be loaded |
| 20 | typed with no scheme | `bank.example` | on | yes | no answer | `bank.example` | a page that says it could not be loaded |
| 21 | `http:` in the address | `bank.example` | on | yes | a certificate that cannot be checked | nobody | the certificate warning |

5,472 navigations were worked for the rules under the table.

The rows are worked by the model, which fails if one ends otherwise than is written beside it in its examples. Under the table it works 5,472 navigations: every combination of how the address arrived, eighteen hosts, the setting, what the try meets, six sets of hosts that the person agreed for, whether the site has asked always to be reached with encryption, and the kind of window. What should happen is written out a second time in the examples, rule by rule from NH1 to NH8, and the model fails wherever the two differ: in what happens, in whether a try with encryption is made, or in the page that asks, its sentences, its buttons and its drawing.

### 7.3 Hosts that are never asked about

| Host | Counts as | Asked about, where encryption is tried first |
| --- | --- | --- |
| `localhost` | this computer | no |
| `LOCALHOST` | this computer | no |
| `localhost.` | this computer | no |
| `app.localhost` | this computer | no |
| `127.0.0.1` | this computer | no |
| `127.255.255.254` | this computer | no |
| `[::1]` | this computer | no |
| `10.0.0.5` | the local network | no |
| `10.255.255.255` | the local network | no |
| `172.16.0.1` | the local network | no |
| `172.31.255.255` | the local network | no |
| `192.168.0.1` | the local network | no |
| `192.168.255.255` | the local network | no |
| `169.254.10.2` | the local network | no |
| `[fc00::1]` | the local network | no |
| `[FD00::1]` | the local network | no |
| `[fe80::1]` | the local network | no |
| `[febf::1]` | the local network | no |
| `printer` | the local network | no |
| `Printer` | the local network | no |
| `nas.local` | the local network | no |
| `nas.local.` | the local network | no |
| `router.home.arpa` | the local network | no |
| `build.internal` | the local network | no |
| `site.test` | the local network | no |
| `9.255.255.255` | public | yes |
| `11.0.0.1` | public | yes |
| `126.0.0.1` | public | yes |
| `128.0.0.1` | public | yes |
| `172.15.255.255` | public | yes |
| `172.32.0.1` | public | yes |
| `192.167.1.1` | public | yes |
| `192.169.1.1` | public | yes |
| `169.253.1.1` | public | yes |
| `169.255.1.1` | public | yes |
| `203.0.113.7` | public | yes |
| `[2001:db8::1]` | public | yes |
| `[fec0::1]` | public | yes |
| `[fb00::1]` | public | yes |
| `[fd::1]` | public | yes |
| `example.org` | public | yes |
| `localhost.example.org` | public | yes |
| `local.example` | public | yes |
| `site.contest` | public | yes |
| `home.arpa.example` | public | yes |
| `example.dev` | public | yes |
| `ns.example.arpa` | public | yes |
| `a.localhost.example.org` | public | yes |
| `www.test.example.org` | public | yes |
| `10.1.2.3.example.org` | public | yes |
| `0.0.0.0` | public | yes |
| `100.64.0.1` | public | yes |
| `170.254.1.1` | public | yes |
| `173.16.0.1` | public | yes |
| `193.168.1.1` | public | yes |
| `198.168.1.1` | public | yes |
| `[fe7f::1]` | public | yes |
| `[fd0::1]` | public | yes |

The rows from `9.255.255.255` on are the neighbours of each range, and names that only look like the others.

### 7.4 The page, drawn

After a name typed without a scheme; and after an `http:` address in Privacy first, in a private window, where a certificate arrived and could not be checked.

```text
+------------------------------------------------------------------------------+
| example.org could not be reached with encryption                             |
|                                                                              |
| This browser asked for https://example.org and got no answer. The site may   |
| have no encryption, or someone on the network may be blocking it.            |
| You typed no http:// or https://, so this browser tried encryption first.    |
| Without encryption, anyone on the network between you and this site can read |
| and change what you send and receive.                                        |
| If you open it, this browser goes on opening example.org without encryption  |
| until you close the browser.                                                 |
|                                                                              |
| [ Go back ]   [ Try again ]   [ Open http://example.org without encryption ] |
|   If https://example.org opens in another browser on this computer, report   |
|   the site.                                                                  |
|   [ Report this site ]                                                       |
+------------------------------------------------------------------------------+

+------------------------------------------------------------------------------+
| example.org could not be reached with encryption                             |
|                                                                              |
| This browser asked for https://example.org, and the certificate that arrived |
| could not be checked. The site may have no working encryption, or someone on |
| the network may be standing in for it.                                       |
| You are asked because this browser is set to try encryption first.           |
| Without encryption, anyone on the network between you and this site can read |
| and change what you send and receive.                                        |
| If you open it, this browser goes on opening example.org without encryption  |
| until the last private window is closed.                                     |
|                                                                              |
| [ Go back ]   [ Try again ]   [ Open http://example.org without encryption ] |
|   If https://example.org opens in another browser on this computer, report   |
|   the site.                                                                  |
|   [ Report this site ]                                                       |
+------------------------------------------------------------------------------+
```

### 7.5 Beside the other browsers

| Question | What others say | Ours |
| --- | --- | --- |
| Is there such a page? | Firefox, in its HTTPS-Only Mode: "If HTTPS-Only Mode is enabled and an HTTPS version of a site is not available, you will see a Secure Site Not Available page."[11] Chrome's makers announced in October 2025 that Chrome "will ask for the user's permission before the first access to any public site without HTTPS".[12] | In Privacy first for every `http:` address; in both modes after a name typed without a scheme |
| How long does an answer hold? | Firefox, after "Continue to HTTP Site": "HTTPS-Only Mode will be turned off temporarily for that site."[11] | Until the browser is closed, or the last private window (NH4) |
| Which hosts are left out? | Chrome's variant is "for public sites only".[12] | NH5 |

## 8. Slow pages, what gets no message, and dangerous sites

### 8.1 A slow page

**NG1. While a page loads, two things show it.** The reload button is a stop button, with the name "Stop". And a thin line along the lower edge of the toolbar moves. Both begin when the load begins and end when it ends, however long that takes. Keeping people "informed about what is going on" is the first of Nielsen's rules,[1] and his advice on waiting is that for "delays of more than 1 second" the system should show that it is working.[3] It matters more here because scripts run slowly until phase 3 of the roadmap.

**NG2. The moving line shows that something is happening, not how much is left.** The browser does not know how much of a page is still to come, so the line does not fill up and shows no percentage. With the setting `accessibility.motion` at less motion, or the system set so, the line is shown and stands still ([settings](settings.md#56-accessibility) has the sentence); the stop button is then the sign. The W3C asks that a person can "pause, stop, or hide" what moves by itself for more than five seconds beside other content.[2] The setting is that way; "Stop" ends the load, and the line with it.

**NG3. Nothing is said twice, and no words are added for a slow page.** A screen reader is told "Loading example.org" once when a load starts and "Page loaded" once when it ends, and nothing in between. No message appears because a page is slow. Nielsen's rule of thumb for long waits is that "percent-done progress indicators should be used for operations taking more than about 10 seconds",[3] and the browser cannot give one, because it does not know how much of a page is still to come (NG2). What it gives instead, for as long as the load lasts, is the moving line and the stop button; a line of words after some seconds would say nothing that those two do not. That is a judgement.

**NG4. A page that is busy after it has loaded.** A page can stop answering because its script is at work, long after the load has ended. The moving line should then be shown again, and "Stop" should stop the script. The engine has no way to tell the window that a page is busy and no call that stops a page ([section 16](#16-what-this-needs-from-the-engine-and-the-window)), so this rule waits, and until then a page that hangs shows nothing. That is a gap, and [section 20](#20-assumptions-and-limits) names it.

### 8.2 What gets no message

Principle 3 of the UX direction is that the browser speaks first only when the person must decide. These things happen on a page and bring no line, no page of ours and no question. The table says where a person who goes looking finds each.

| What happens | Why no message | Where the person finds it |
| --- | --- | --- |
| The blocker stops a request of the page | It is what the person wants, most of the time | The number on the site button, and the list behind "Show" ([the site button](site-button.md#8-the-list-behind-show), section 8) |
| A site breaks because of what the blocker stopped | The browser cannot tell a broken page from a whole one | "Site not working?" in the site button's panel: step 1 turns blocking off for the site and reloads, step 2 opens the report ([the site button](site-button.md#56-site-not-working), section 5.6) |
| A page asks for the location, the camera or the like without a click, and is refused quietly | The page asked; the person did not ([rule PG3 of permission prompts](permission-prompts.md#51-the-rules)) | The row "asked, not answered" in the site button's panel, with "Show the question". The browser adds nothing to the page: what the page shows in the place of a map is the page's own |
| An embedded site gets no cookies, in Privacy first | It is the mode the person chose | The line "Protection mode" in the site button's panel; the report names the settings |
| A sign-in is gone after the browser was closed, in Privacy first | The same | Settings, Privacy and protection |
| A site answers with an error and a page of its own | The site's page is the answer | On the page |
| A part of a page fails to load: a picture, a script, a frame | The page goes on, and often nothing is missing that a person would see | Nowhere yet: developer tools are not placed in the roadmap |
| A part of a page is asked for without encryption | On a page that came with encryption it is the engine's matter; on a page that the person agreed to open without encryption it loads as the page asks (NH10) | Nowhere, as for any part of a page |
| The whole browser stops | It is asked about at the next start, each time (#177) | The question of [section 5.12 of the UX direction](../ux-direction.md#512-updates-and-attention), which is not this document's |

Section 5.12 of the UX direction has "the complete list of times the browser speaks first". It has a row for a certificate that is wrong, "A warning in the panel or the page, with the safe choice first", which section 6 fills in. The line of section 4, the page for a load that failed and the page that asks are not on it, although section 5.14 and item 8 of section 8 of the same document ask for the first two. [Follow-up 10](#19-proposed-follow-ups) proposes the rows.

### 8.3 Dangerous sites

**NX1. The browser has no protection against dangerous sites, and nothing may suggest that it has.** No list of sites that deceive or harm is in the browser, and it sends no address to anyone to ask. The roadmap has phishing protection among the things not yet placed in a phase. So no sentence of the interface says "safe", the shield of the site button stands for blocking and for nothing else ([its rule SB7](site-button.md#32-the-rules)), and the welcome page does not list protection from dangerous sites among the things the browser does. A person who searches the settings for it should be told so. The settings have no such answer yet: [follow-up 6](#19-proposed-follow-ups) proposes the sentence "This browser does not yet warn you about dangerous sites." for the settings' answers to searches that match no setting.

**NX2. The blocker never stops the tab's own document.** That is [rule BQ5 of the blocker's lists](../blocker-lists.md#91-the-rules), and it answers what the site button's specification asked: there is no page for "this page was blocked", because it does not happen. If a rule of a list matches the address in the address field, the page is loaded all the same. A list of dangerous sites works by stopping the document, which is why the blocker's lists do not take one (its rule BL4).

**NX3. The frame for the day that protection is placed.** It will be a warning of the family of sections 6 and 7, and these hold for it already. The document is stopped before anything is sent to the site. The page says who says that the site is dangerous, by name, and that the browser itself has not looked. The way back is first and has focus. Whether going on is offered is decided then; Chrome offers it, with the words "This isn't recommended."[13] How the browser learns which sites are dangerous is an own request or close to one, so by [rule UR4 of own requests](../own-requests.md#4-the-rules-about-the-list) it is a change to that document first; [its section 3.8](../own-requests.md#38-what-will-add-a-row-later) already names the two ways, "Lists fetched from someone, or addresses sent to someone". Chrome's protection rests on a list that its maker keeps.[13] No address a person visits is sent to anyone without that person having agreed to exactly that.

## 9. The report

### 9.1 The rules

**NR1. Four ways in, and none of them sends anything.** Step 2 of "Site not working?" in the site button's panel; "Report this site" on a page of ours, under "More" on the certificate warning and on the page that asks; "Report a problem" in Settings, under About; and the address `about:report` typed into the address field, which opens a report about the browser, since no tab stands behind it. The first three open the report page in a new tab beside the tab they came from, in the same kind of window. Opening it causes no request.

**NR2. A report is a text.** It is a few lines of plain words in a fixed order. The first says what kind of report it is; each line after it begins with what it is: "Site:", "Problem:", "Browser:". The addresses that were blocked follow their line, one to a line and set in. A report has no part that a person cannot read: no code, no file, no picture, no identifier of the copy or of the person. [Section 9.2](#92-the-parts-of-a-report) lists every part.

**NR3. What the browser knows, it takes once, from the tab, when the report is opened.** The host, the settings, whether blocking is on, what was blocked, what was on screen. If that tab moves on afterwards, the report does not change. The list of what was blocked is copied at that moment; the report page holds the copy while it is open and nothing holds it afterwards, so the list still lives and dies with its page, as [rule SL7 of the site button](site-button.md#81-the-rules) has it. The browser takes nothing from the content of the page: no picture of it, none of its text, no cookie, nothing that was typed into it, and nothing from other tabs or from the history.

**NR4. A report of a site always has six lines; five parts only if ticked.** Always: that a site does not work, the host, what goes wrong, the version and the kind of computer, the protection settings, and whether blocking is on for the site. A description, if the person writes one, is a line more. When a line of section 4, a page of ours or a warning was on screen in that tab, its sentence is a line too, because it is the reason for the report. Only if the person ticks them: the address of the page; the addresses that were blocked on it, 200 at most; the date of the blocker's lists in use; what the page asked for and did not get; and the engine's own words about a failure. The host is always there because a report of a site that does not name the site says nothing. A report about the browser is shorter (NR9).

**NR5. The text on the page is the report, whole.** The page shows the report in a field that can be read and selected and not typed into. It changes as the person chooses, writes and ticks. "Copy the report" copies exactly that text, and nothing is added or left out on the way.

**NR6. An address in a report is shortened,** wherever it stands: the page's, a blocked one, and one in the engine's words (NR7). The user name and password are never in it, nor what follows a `?`, nor what follows a `#`: those parts are where addresses carry what was searched for, session keys and links that sign a person in. [Section 9.5](#95-addresses-shortened) has examples. The path stays, because a fault is often on one page and not on another. A path can itself hold something private, as the fifth row of section 9.5 shows; so the tick says in its words that the path stays, and the person sees the address in the report before they copy it. Mozilla's tool takes the other course: it sends the whole address and "allows you to edit the URL before reporting, enabling you to remove any personal information".[5] Shortening for everyone asks nothing of the person; someone who wants to give more can write it into the description.

**NR7. The description is the person's own words, as one line.** It is not asked for. A line break and every control character become a space, and a run of spaces becomes one, so that a description cannot bring a line of its own into the report that looks like one of the browser's. Characters that cannot be seen and belong to no word, and the ones that turn the direction of the text round, are taken out, so that the report reads on the page as it is; the two joiners that some scripts and some pictures need stay. It ends at 1,000 characters, counted so that none is cut in half. Under the field stands: "Leave out passwords, names and anything else that is private: the form is public." The engine's words are made one line of at most 1,000 characters in the same way before they go into a report. Each address in them is shortened as NR6 has it, wherever the browser can find one: what begins with a scheme and `://`, and what begins with `data:` or `blob:`. They are otherwise as the engine gave them. An address that the engine wrote in some other way would stay whole; the person sees the words in the report before copying it, and the check of NT3 plants an address in them.

**NR8. Nothing is chosen in advance, and nothing is offered that is not there.** No choice of "What goes wrong?" is marked and no tick is set when the page opens, and none is remembered from an earlier report ([principle 7 of the UX direction](../ux-direction.md#51-principles)). A tick is on the page only when there is something behind it: the one for blocked addresses when something was blocked, the one for the date of the lists when the blocker has lists in use, the one for what the page asked for when there is such a thing, and the one for the engine's words when the engine said something. The tick for the address of the page is always there. A choice, once made, can be changed and not taken back; "Something else" is there for that.

**NR9. A problem with the browser itself is reported from the same page.** "Report a problem" in Settings, or the address `about:report`, opens the report page with another heading and other choices. Such a report holds what goes wrong, the description, and the version and kind of computer: three or four lines, and nothing about any site or tab. It goes to the same public form. Under the form's button stands the one exception: "If you have found a security problem, do not post it in the public form, where everyone can read it. Report it in the private form. That form is another page of code.example: it opens in a new tab, and it needs an account with it too.", with a button that opens the private form which [the repository's security policy](../../../SECURITY.md) names.

**NR10. From a private window.** The report page opens in a private window and its tab is forgotten with that window, like any tab. A sentence under the first says what a person may not have thought of: "You opened this from a private window. A report names the site you had open there." The report itself is the same as from an ordinary window: it does not say which kind of window it came from.

**NR11. A site that is already known.** If the copy of the public list names the site, the page says so under its first sentence: "example.org is already on the public list of sites that do not work yet. You need not report it again." The person can still make a report; the fault may be another one.

**NR12. A report is not a crash report, and neither rides on the other.** A crash report is asked about after a crash, each time, with its own consent and its own text, and #177 specifies it. A report of this document holds nothing that a crash leaves behind: no record of what the program was doing, no memory, no list of open tabs. The question after a crash does not offer a report of a site, and the report page does not offer to send a crash. The page "This page stopped working" of section 5 offers "Try again" and a report of the site, and nothing about the crash. A report opened from it names that heading as what the browser showed, like any report opened from a page of ours, and a report about the browser can say that the browser closed by itself. Both are sentences of this document that the person saw or chose; neither is what a crash leaves behind. Vivaldi's first-run screen says of its crash reports that they "include the most recently visited webpage" (seen); here the two are separate things, so that agreeing to one is never agreeing to the other.

**NR13. The browser keeps nothing.** No copy of a report, no list of sites reported, no count of reports, in the profile or anywhere. Closing the report page ends it. A report page is not among the tabs that are restored when the browser starts again: it would come back without the facts of the tab it was opened from.

### 9.2 The parts of a report

| Part | In the report | Its line | Where the browser has it from |
| --- | --- | --- | --- |
| What kind of report it is | always | A site does not work | How the report page was opened |
| The host of the page | always | Site: {host} | The address of the tab the report was opened from, at that moment |
| What goes wrong | always; "not said" until a choice is made | Problem: {problem} | The person's choice on the report page |
| A description | only if the person writes one | Description: {description} | What the person types, as one line of at most 1,000 characters |
| What the browser showed | only when a line of section 4, a page of ours or a warning was on screen in that tab | The browser showed: {sentence} | The line or the heading that was on screen: a sentence of this document |
| The browser's version and the kind of computer | always | Browser: version {version}, {platform} | The running browser. The kind of computer is the one a download of an update names (own requests, request O3) |
| The protection mode and its three working settings | always | Protection: {mode}; cookies of embedded sites {cookies}; pages without encryption {http}; site data at close {close} | The settings, as they stand |
| Whether blocking is on for the site | always: "on", "off for this site", "off for all sites" or "not working" | Blocking on this site: {blocking} | The stored switch for that site and the one in Settings, and whether the blocker's lists were loaded |
| The address of the page | only if ticked | Page: {address} | The tab's address, shortened as section 9.5 shows |
| What was blocked on the page | only if ticked; the tick is there only when something was blocked | Blocked on this page: {count} | The list behind "Show" in the site button's panel, as it stood when the report was opened: each different address once, shortened, 200 at most, and then "and {n} more that are not listed" |
| The date of the blocker's lists | only if ticked; the tick is there only when lists are in use | Blocker's lists: of {date} | The date of the lists file in use (rule BF4 of the blocker's lists) |
| What the page asked for and did not get | only if ticked; the tick is there only when there is such a thing | Asked for and not got: {kinds} | The rows "asked, not answered" of the site button's panel for that document |
| The engine's own words about a failure | only if ticked; the tick is there only when there are any | The engine reported: {text} | What stands behind "Details" on the page of ours or under "More" on the warning: one line of at most 1,000 characters, with each address in it shortened |

The kind of computer is in the report because a fault is often on one system only. The protection settings are in it because a site that fails in Privacy first and not in User-friendly points at cookies, and the mode alone would not say whether the person has changed a setting by hand.

### 9.3 The report page

As it opens from the site button's panel, on a page of `www.example.org` in Privacy first.

```text
+------------------------------------------------------------------------------+
| Report a site that does not work                                             |
|                                                                              |
| Nothing on this page is sent anywhere. You make the report here, copy it,    |
| and post it yourself in a public form.                                       |
|                                                                              |
| What goes wrong?                                                             |
|   ( ) The page stays blank or does not load                                  |
|   ( ) Part of the page is missing or looks wrong                             |
|   ( ) Buttons, forms or menus do not respond                                 |
|   ( ) Video or sound does not play                                           |
|   ( ) I cannot sign in                                                       |
|   ( ) The site says that this browser is not supported                       |
|   ( ) The page is very slow                                                  |
|   ( ) Something else                                                         |
| Describe it, if you like                                                     |
|   [                                                                        ] |
|   Leave out passwords, names and anything else that is private: the form is  |
|   public.                                                                    |
| Add to the report                                                            |
|   [ ] The address of the page: its path stays, and what follows a ? or a #   |
|       is left out                                                            |
|   [ ] The addresses that were blocked on this page, each without what        |
|       follows a ? or a #                                                     |
|   [ ] The date of the blocker's lists in use                                 |
|   [ ] What this page asked for and did not get                               |
|                                                                              |
| The report, in full                                                          |
|   : A site does not work                                                     |
|   : Site: www.example.org                                                    |
|   : Problem: not said                                                        |
|   : Browser: version 1.4.2, windows-x86_64                                   |
|   : Protection: Privacy first; cookies of embedded sites blocked; pages      |
|   : without encryption asked about; site data at close deleted               |
|   : Blocking on this site: on                                                |
|   This is everything. Nothing is added when you copy it, and this browser    |
|   keeps no copy.                                                             |
| [ Copy the report ]                                                          |
|   This opens a page of code.example in a new tab, and sends it nothing of    |
|   the report. To post there you need an account with it. What you post can   |
|   be read by everyone, under your account's name.                            |
| [ Open the public form ]                                                     |
|   The sites that are known not to work yet, and why. Opening it loads a page |
|   of code.example in a new tab.                                              |
| [ Open the public list of sites ]                                            |
+------------------------------------------------------------------------------+
```

Filled in, with two ticks.

```text
+------------------------------------------------------------------------------+
| Report a site that does not work                                             |
|                                                                              |
| Nothing on this page is sent anywhere. You make the report here, copy it,    |
| and post it yourself in a public form.                                       |
|                                                                              |
| What goes wrong?                                                             |
|   ( ) The page stays blank or does not load                                  |
|   (o) Part of the page is missing or looks wrong                             |
|   ( ) Buttons, forms or menus do not respond                                 |
|   ( ) Video or sound does not play                                           |
|   ( ) I cannot sign in                                                       |
|   ( ) The site says that this browser is not supported                       |
|   ( ) The page is very slow                                                  |
|   ( ) Something else                                                         |
| Describe it, if you like                                                     |
|   [ The price list under the picture is empty.                             ] |
|   Leave out passwords, names and anything else that is private: the form is  |
|   public.                                                                    |
| Add to the report                                                            |
|   [x] The address of the page: its path stays, and what follows a ? or a #   |
|       is left out                                                            |
|   [ ] The addresses that were blocked on this page, each without what        |
|       follows a ? or a #                                                     |
|   [x] The date of the blocker's lists in use                                 |
|   [ ] What this page asked for and did not get                               |
|                                                                              |
| The report, in full                                                          |
|   : A site does not work                                                     |
|   : Site: www.example.org                                                    |
|   : Problem: Part of the page is missing or looks wrong                      |
|   : Description: The price list under the picture is empty.                  |
|   : Browser: version 1.4.2, windows-x86_64                                   |
|   : Protection: Privacy first; cookies of embedded sites blocked; pages      |
|   : without encryption asked about; site data at close deleted               |
|   : Blocking on this site: on                                                |
|   : Page: https://www.example.org/guide/start                                |
|   : Blocker's lists: of 2 March 2027                                         |
|   This is everything. Nothing is added when you copy it, and this browser    |
|   keeps no copy.                                                             |
| [ Copy the report ]                                                          |
|   This opens a page of code.example in a new tab, and sends it nothing of    |
|   the report. To post there you need an account with it. What you post can   |
|   be read by everyone, under your account's name.                            |
| [ Open the public form ]                                                     |
|   The sites that are known not to work yet, and why. Opening it loads a page |
|   of code.example in a new tab.                                              |
| [ Open the public list of sites ]                                            |
+------------------------------------------------------------------------------+
```

Opened from Settings, under About.

```text
+------------------------------------------------------------------------------+
| Report a problem with this browser                                           |
|                                                                              |
| Nothing on this page is sent anywhere. You make the report here, copy it,    |
| and post it yourself in a public form.                                       |
|                                                                              |
| What goes wrong?                                                             |
|   ( ) The browser closed by itself or stopped responding                     |
|   ( ) Something in the browser's own windows looks wrong or does not respond |
|   (o) A setting does not do what its sentence says                           |
|   ( ) Something else                                                         |
| Describe it, if you like                                                     |
|   [                                                                        ] |
|   Leave out passwords, names and anything else that is private: the form is  |
|   public.                                                                    |
|                                                                              |
| The report, in full                                                          |
|   : A problem with the browser                                               |
|   : Problem: A setting does not do what its sentence says                    |
|   : Browser: version 1.4.2, windows-x86_64                                   |
|   This is everything. Nothing is added when you copy it, and this browser    |
|   keeps no copy.                                                             |
| [ Copy the report ]                                                          |
|   This opens a page of code.example in a new tab, and sends it nothing of    |
|   the report. To post there you need an account with it. What you post can   |
|   be read by everyone, under your account's name.                            |
| [ Open the public form ]                                                     |
|   If you have found a security problem, do not post it in the public form,   |
|   where everyone can read it. Report it in the private form. That form is    |
|   another page of code.example: it opens in a new tab, and it needs an       |
|   account with it too.                                                       |
| [ Open the private form ]                                                    |
+------------------------------------------------------------------------------+
```

In the drawings, `code.example` stands for the host of the public form, and `( )` and `[ ]` for a choice and a tick that are not set.

### 9.4 Reports, worked

With nothing chosen and nothing ticked:

```text
A site does not work
Site: www.example.org
Problem: not said
Browser: version 1.4.2, windows-x86_64
Protection: Privacy first; cookies of embedded sites blocked; pages without encryption asked about; site data at close deleted
Blocking on this site: on
```

With a choice, a description and every tick that the page offers, which is four here, since the engine said nothing. The page had eleven blocked requests to seven different addresses; the address of the page had a session key after a `?`, and one of the blocked addresses a visitor's number, and neither is in the report.

```text
A site does not work
Site: www.example.org
Problem: Part of the page is missing or looks wrong
Description: The price list under the picture is empty.
Browser: version 1.4.2, windows-x86_64
Protection: Privacy first; cookies of embedded sites blocked; pages without encryption asked about; site data at close deleted
Blocking on this site: on
Page: https://www.example.org/guide/start
Blocked on this page: 11 requests
  https://tracker.example/pixel.gif
  https://tracker.example/collect
  wss://live.tracker.example/socket
  https://ads.example.net/banner.js
  https://cdn.example.net/track.js
  https://ads.example.net/frame.html
  https://stats.example.com/analytics.js
Blocker's lists: of 2 March 2027
Asked for and not got: the location
```

Opened from a page of ours, in User-friendly, with the tick for the engine's words:

```text
A site does not work
Site: example.org
Problem: The page stays blank or does not load
The browser showed: The answer from example.org could not be read
Browser: version 1.4.2, windows-x86_64
Protection: User-friendly; cookies of embedded sites kept apart; pages without encryption opened; site data at close kept
Blocking on this site: on
The engine reported: Decompression error
```

About the browser itself:

```text
A problem with the browser
Problem: A setting does not do what its sentence says
Description: "Stronger focus outline" is on, and the outline in the settings is as thin as before.
Browser: version 1.4.2, windows-x86_64
```

384 reports were built from one page with words planted in its address, its blocked requests, the date of its lists, what it asked for, the engine's words, the description and the sentence shown.

For each of them the model fails if a part is in the report without its tick or missing with it; if what follows a `?` or a `#`, a user name or a password is in the report at all, the engine's words included; if a line is no part of section 9.2, is there twice or is out of the order of that table; if the report has another number of lines than the six and what was added; if a description or the engine's words bring a line of their own; or if the text drawn on the page is not the text that is copied.

### 9.5 Addresses, shortened

| The address | In a report |
| --- | --- |
| `https://www.example.org/guide/start` | `https://www.example.org/guide/start` |
| `https://www.example.org/search?q=my+illness` | `https://www.example.org/search` |
| `https://www.example.org/account#orders` | `https://www.example.org/account` |
| `https://ana:pw@www.example.org/` | `https://www.example.org/` |
| `https://www.example.org/reset/8f3a9c?token=abc` | `https://www.example.org/reset/8f3a9c` |
| `http://ana:pw@192.168.1.1:8080/admin?page=2#top` | `http://192.168.1.1:8080/admin` |
| `wss://ana:pw@live.tracker.example/socket?id=77#x` | `wss://live.tracker.example/socket` |
| `ftp://ana:pw@files.example/a.zip?x=1` | `ftp://files.example/a.zip` |
| `file:///home/ana/page.html?x=1#y` | `file:///home/ana/page.html` |
| `data:text/html,<p>hello</p>` | `data:…` |
| `blob:https://www.example.org/1f0c` | `blob:…` |
| `not an address` | `(an address that could not be read)` |
| `https://www.example.org/?session=abc` | `https://www.example.org/` |
| `https://www.example.org:8443/a/?b=1#c` | `https://www.example.org:8443/a/` |
| `ws://ana:pw@live.tracker.example/socket` | `ws://live.tracker.example/socket` |

### 9.6 Beside the other browsers

| Question | What others say | Ours |
| --- | --- | --- |
| Where is the way to report? | Brave: "If the site then works as expected, click the “Report a broken site” button so our developers can investigate and try to fix the broken functionality for other users."[6] Firefox's panel says "If something looks broken on this site, try turning off protections." and Brave's "If this site seems broken, try Shields down." (seen) | The same two steps, in the site button's panel |
| What does a report hold? | Mozilla lists what its tool sends: the address, the choice, the description, and details of the device, among them "Graphics (GPU model, version and rendering capabilities)" and "Security settings (Any antivirus software, antispyware or firewalls installed)".[5] | Six lines, and what is ticked (NR4). Nothing about the graphics card or other programs |
| Does it carry an identifier? | Mozilla's has one for each report, "A single-use Unique User ID", which it says "cannot be used to identify you".[5] | None (NR2) |
| Do reports become public? | Mozilla may file a bug from a report: "as a public platform, the submitted URLs within Bugzilla are publicly visible, but each submission is first manually reviewed to remove any identifiable information".[5] | Public from the start, posted by the person, who is told so before (NW4) |

## 10. Where a report goes

### 10.1 The rules

**NW1. Nothing leaves the browser by itself.** Making a report, choosing, writing, ticking, selecting and copying send nothing to anyone. Three buttons of the report page cause a request, each for the page that the button names, in a new tab (NW6): "Open the public form", "Open the public list of sites", and "Open the private form". [Section 10.2](#102-what-each-act-sends) is the whole list, and test [NT2](#15-tests) watches for anything else.

**NW2. One place, written in one place.** The three addresses are constants of the build, on one host, with encryption, beside the constant that holds the application's name. They are not settings, and a page cannot change them.

**NW3. The address of the form holds nothing of the report.** The service that would host the form can fill a form from the address: "You can use query parameters to open issues."[8] This document does not use that. A report in an address would be sent to that service at the press of a button that says "Open", before the person has seen the form and whether or not they go on to post; it would be written into the history; and a long one would fail: "If you create a URL that exceeds the server limit, the URL will return a 414 URI Too Long error page."[8] So the button opens the bare form, and the person pastes. What reaches the service is what the person posts, when they post it.

**NW4. The form is public, needs an account, and the page says both first.** Above the button stands: "This opens a page of code.example in a new tab, and sends it nothing of the report. To post there you need an account with it. What you post can be read by everyone, under your account's name." [Rule EE3 of the settings](settings.md#41-the-rules) asks the same of a setting: if something leaves the computer because of it, its sentence says what and to whom. The form of the repository as it is today sends a visitor who is not signed in to a sign-in page; that was tried on 11 December 2026 with a request that carried no cookie.

**NW5. A security problem goes privately.** NR9 has the sentence and the button. The private form is the one that [the security policy](../../../SECURITY.md) describes, and it too needs an account.

**NW6. The three pages are pages like any other.** Each opens in a new tab of the same kind of window, so the report page stays as it is beside it. The blocker, the cookies and the site button treat them as they treat any site: they are not pages of the browser's own, and the browser does not sign the person in, fill anything in, or read what they post.

**NW7. A report is not an own request, and does not go through the door.** [Section 3.3 of own requests](../own-requests.md#33-requests-the-person-asks-for) lists "A report that a site does not work" among the requests a person asks for, going to "The makers, or wherever #77 decides". This document decides: the browser sends it to nobody. The door of [its rule UR2](../own-requests.md#4-the-rules-about-the-list) carries three kinds of request and cannot carry a fourth, and nothing here asks it to.

**NW8. A "Send" button is a change to this document first.** One day the makers may have a host that can take a report, so that a person needs no account and nothing is public. Before such a button is built, this document gains: the request, byte for byte, as section 5.1 of own requests gives its three; the rule that the text sent is the text shown, and that the request holds nothing else, no identifier, no cookie and no address of the page it came from; what the host keeps and for how long, and how a person has a report deleted; and the row in section 3.3 of own requests. The privacy notice is looked at again ([rule UN3 of own requests](../own-requests.md#112-the-rules)), and the questions of [section 18](#18-for-the-owner-and-for-the-legal-counsel) come first. The public form stays beside it.

### 10.2 What each act sends

| Act | A request? | To | The address | What of the report is in it |
| --- | --- | --- | --- | --- |
| Open the report page | none |  |  |  |
| Choose what goes wrong | none |  |  |  |
| Write a description | none |  |  |  |
| Tick or untick a part | none |  |  |  |
| Select text of the report | none |  |  |  |
| Press "Copy the report" | none. The report's text is put on the clipboard of this computer |  |  |  |
| Press "Open the public form" | yes: the page that the button names, in a new tab | `code.example` | `https://code.example/browser/reports/new` | nothing |
| Press "Open the public list of sites" | yes: the page that the button names, in a new tab | `code.example` | `https://code.example/browser/known-site-problems` | nothing |
| Press "Open the private form" (a report about the browser) | yes: the page that the button names, in a new tab | `code.example` | `https://code.example/browser/security/report` | nothing |
| Close the report page | none. Nothing is kept |  |  |  |

The addresses are made up; their form is a proposal. The model fails if any act but the three buttons sends something; if a button asks for another address than the one written for it in the examples; if an address has a user name, a password or a part after a `?` or a `#`; if the three are not on one host with encryption; or if the function that gives the form's address gives another one when it is handed a report.

### 10.3 Who is left out

This way of reporting asks a good deal of a person: an account with a service they may not use, and a post under that account's name that everyone can read and that names a site they visit. Some people will not report because of it, and they are likely to be the people the browser is for. That is a finding about this design, and its severity is major: the reports that would help most are the ones about sites that people would rather not name in public. The remedy is NW8, which needs a host and someone to read what arrives; [section 18](#18-for-the-owner-and-for-the-legal-counsel) puts it to the owner. Until then the report page says plainly what posting means, so that nobody learns it afterwards.

## 11. The public list of sites

### 11.1 The rules

**NL1. One public file.** The roadmap makes two promises about sites. It names 200 that the browser aims to work on, in [`docs/measurements/compatibility-target-sites.csv`](../../../ROADMAP.md#compatibility-target). And among its privacy commitments: "Sites that block it are contacted and listed publicly." The public list is the second, widened to every site that is known not to work, whatever the cause. It is one file in the repository, beside the first; the name `known-site-problems.csv` is a proposal. It is changed by pull request like any file, so every row has a history that anyone can read.

**NL2. A row is about a site, never about a person.** It holds the site name, what does not work, the cause, the state, the day it was confirmed, the issue where the work is followed, and the version that fixed it. It does not hold who reported, how many reported, or an address beyond the site name. The causes are four: the engine, the blocker, "refuses this browser", and the site itself. The states are three: confirmed, site contacted, fixed.

**NL3. A row needs someone who has seen the fault.** A report alone does not put a site on the list. Someone of the makers opens the site in the browser and sees what the report says; only then is there a row. webcompat.com, where such reports are collected for several browsers, works the same way: "One member of our community tries to reproduce the issue."[7] A report that cannot be followed is answered in the form with a question.

**NL4. What follows depends on the cause.** [Section 11.3](#113-what-becomes-of-a-report) has a row for each. A site that the blocker breaks can be mended in the makers' own list on the day it is found, and the fault is passed on to the writers of the list that caused it ([rule BL7 of the blocker's lists](../blocker-lists.md#31-the-rules)). A fault of the engine becomes an issue. A site that refuses the browser by name is written to, as the roadmap commits, and the row's state says so from that day; webcompat.com does the like where a site's own code is at fault: "If the issue is caused by incompatible code, the community tries to contact the site owner or company behind it and suggest a fix."[7] Writing to a site's owners is a letter from the project ([section 18](#18-for-the-owner-and-for-the-legal-counsel)).

**NL5. The two lists meet in one column.** A site of the 200 that is on the public list is a gap in the compatibility target, and the phase gate of the roadmap, "Stable for daily use on the target sites", can be read off the two files together. No number of reports is kept or published: the browser counts nothing, and a count of public posts would measure who has an account.

**NL6. A version of the browser carries a copy, and asks nobody.** When a version is built, the rows that are not fixed go into it as a small table of three columns: site name, cause, state. The browser uses it for two things: the line of section 4 for a site whose cause is "refuses this browser", and the sentence of NR11 on the report page. It is as old as the version, and the line says so in its words (NM2). It is never fetched by itself: a list that the browser fetched would be a fourth own request, which [rule UR1 of own requests](../own-requests.md#4-the-rules-about-the-list) rules out, and a newer list arrives with a newer version. The lookup is made on the computer and tells nobody which sites a person visits.

**NL7. A row can be wrong, and can be put right.** A site's owners, or anyone, can say in the row's issue that a site works again or never refused the browser. A row that is fixed stays in the file with the version that fixed it, and leaves the copy. How a row about a site that refuses the browser is to be worded is question 3 of [section 18](#18-for-the-owner-and-for-the-legal-counsel), and no such row is written before it is answered.

### 11.2 The list, as an example

| site | what does not work | cause | state | since | issue | fixed in |
| --- | --- | --- | --- | --- | --- | --- |
| `video.example` | Films do not play: the site needs protected video | the engine | confirmed | 2027-03-02 | 9001 |  |
| `shop.example` | The basket stays empty | the blocker | fixed | 2027-02-11 | 9002 | 1.4.1 |
| `bank.example` | Answers "browser not supported" to this browser's name | refuses this browser | site contacted | 2027-02-20 | 9003 |  |
| `mail.example` | Answers with an empty page to this browser's name | refuses this browser | confirmed | 2027-03-01 | 9004 |  |
| `blog.example` | The archive page is broken in every browser | the site itself | confirmed | 2027-03-04 | 9005 |  |

Every row is made up, the issue numbers included.

### 11.3 What becomes of a report

| # | The report says | Seen by the makers? | The row | What follows |
| --- | --- | --- | --- | --- |
| 1 | `news.example`: The comments do not load. With blocking off they do | yes | news.example, the blocker, confirmed | A rule in the makers' own list that lets the request go, and a report to the writers of the list that broke the site (rule BL7 of the blocker's lists) |
| 2 | `films.example`: Video stays black | yes | films.example, the engine, confirmed | An issue for the engine; the row links to it |
| 3 | `tickets.example`: The site answers "Please use a supported browser" | yes | tickets.example, refuses this browser, confirmed | The site's owners are written to; the row's state becomes "site contacted" on that day |
| 4 | `diary.example`: A page of the site is broken in every browser | yes | diary.example, the site itself, confirmed | The row says so; the site's owners are told if a way to reach them is found |
| 5 | `forum.example`: "It does not work", and nothing more | no | none | The person is asked for more in the form; no row until someone has seen the fault |
| 6 | `chat.example`: "Your engine is at fault", and nobody can see the fault | no | none | The person is asked for more in the form; no row until someone has seen the fault |
| 7 | `mail.example`: A second report of a site on the list | yes | none added: the site is listed | The report is joined to the row's issue and closed |
| 8 | `mail.example`: "It does not work", and nothing more, about a site on the list | no | none added: the site is listed | The report is joined to the row's issue and closed |

### 11.4 The copy in the browser

| Site | In the copy? | On a page of the site | On the report page |
| --- | --- | --- | --- |
| `video.example` | yes: the engine, confirmed | nothing | video.example is already on the public list of sites that do not work yet. You need not report it again. |
| `shop.example` | no: fixed | nothing | nothing |
| `bank.example` | yes: refuses this browser, site contacted | The line: bank.example turned this browser away when this version was made. Its owners have been asked to stop. | bank.example is already on the public list of sites that do not work yet. You need not report it again. |
| `mail.example` | yes: refuses this browser, confirmed | The line: mail.example turned this browser away when this version was made. | mail.example is already on the public list of sites that do not work yet. You need not report it again. |
| `blog.example` | yes: the site itself, confirmed | nothing | blog.example is already on the public list of sites that do not work yet. You need not report it again. |
| `example.org` | no: not on the list | nothing | nothing |

The model fails if the copy is not the four rows written in its examples, three columns each and none of them fixed; if a site listed for another cause gets the line; or if a site is looked up by its whole host and so missed on `www.`, or found by a name that only ends like it.

## 12. Keyboard, pointer and focus

### 12.1 The rules

**NK1. Everything on these screens works from the keyboard,** with a visible ring on the control that has focus, and every control is at least 24 by 24 logical pixels and preferably 32, as [the UX direction](../ux-direction.md#8-what-the-minimal-window-of-55-should-already-respect) asks of every control.

**NK2. Tab moves through a page of ours in the order of [section 12.2](#122-where-tab-stops),** then on to the toolbar and round again, as on any page. A page of ours is not a dialog and holds nobody in. When such a page appears, focus is on its first button. On a page for a load that failed that is "Try again"; on the one page that has no button of its own it is "Details" where the engine said something, and the page itself where it did not. It is "Go back" on both warnings; and the choices of "What goes wrong?" on the report page. (The model's runs leave the toolbar out and go round within the page.)

**NK3. "More" and "Details" open and close in place,** with Enter or Space, and focus stays on the button. What opens comes after the button in the order of Tab. Nothing opens by itself.

**NK4. On the report page the order is the order of doing:** what goes wrong, the description, the ticks, the report's text, "Copy the report", "Open the public form". The text comes before the button that copies it, so that a person who moves by Tab passes what will be copied before they copy it.[2]

**NK5. Escape.** In the line, Escape closes it and puts focus back in the page, and so does pressing "Close": a button that is gone cannot keep focus. On a warning and on a page for a load that failed, Escape does what it does on any page that is not loading: nothing. It is not "Go back" and not "Try again".

**NK6. The line does not take focus, and can be reached.** F6, which moves between the toolbar and the page ([the UX direction](../ux-direction.md#511-keyboard-and-accessibility), section 5.11), stops at the line when one is shown: toolbar, line, page. Tab reaches the line's buttons in the same place, after the last control of the toolbar and before the page. The pointer presses the line's buttons; a click elsewhere on the line does nothing.

### 12.2 Where Tab stops

| Screen | Stops, in order |
| --- | --- |
| The line | "Close" |
| The line for a kind of address | "Copy the address", "Close" |
| A page for a load that failed (kind "unreadable", with the engine's words) | "Try again", "Report this site", "Details" |
| A page for a load that failed (kind "port") | none: the page has no control, and focus is on the page itself |
| The certificate warning, as it opens | "Go back", "Try again", "More" |
| The same, with "More" open | "Go back", "Try again", "More", "Report this site", "Open example.org anyway" |
| The same, for a site that has asked always to be reached with encryption | "Go back", "Try again", "More", "Report this site" |
| The page that asks | "Go back", "Try again", "Open http://example.org without encryption", "Report this site" |
| The report page, for a site | "What goes wrong?", "Describe it, if you like", "The address of the page: its path stays, and what follows a ? or a # is left out", "The addresses that were blocked on this page, each without what follows a ? or a #", "The date of the blocker's lists in use", "What this page asked for and did not get", "The report, in full", "Copy the report", "Open the public form", "Open the public list of sites" |
| The report page, opened from a page of ours | "What goes wrong?", "Describe it, if you like", "The address of the page: its path stays, and what follows a ? or a # is left out", "The date of the blocker's lists in use", "What the browser's engine reported, in its own words, with what follows a ? or a # left out of each address", "The report, in full", "Copy the report", "Open the public form", "Open the public list of sites" |
| The report page, opened from About | "What goes wrong?", "Describe it, if you like", "The report, in full", "Copy the report", "Open the public form", "Open the private form" |

### 12.3 Runs of keys, worked

| # | Screen | Keys, from the control that has focus when the screen opens | Focus ends on | "More" or "Details" is | Pressed |
| --- | --- | --- | --- | --- | --- |
| 1 | The line for a kind of address | Tab | "Close" |  | nothing |
| 2 | The line for a kind of address | Tab, Tab | "Copy the address" |  | nothing |
| 3 | The line | Enter | the page: the line is gone |  | "Close" |
| 4 | A page for a load that failed | Tab, Tab | "Details" | closed | nothing |
| 5 | A page for a load that failed | Tab, Tab, Enter | "Details" | open | nothing |
| 6 | A page for a load that failed | Tab, Tab, Space, Space | "Details" | closed | nothing |
| 7 | A page for a load that failed | Tab, Enter | "Report this site" | closed | "Report this site" |
| 8 | The certificate warning | Tab, Tab | "More" | closed | nothing |
| 9 | The certificate warning | Tab, Tab, Enter | "More" | open | nothing |
| 10 | The certificate warning | Tab, Tab, Space | "More" | open | nothing |
| 11 | The certificate warning | Tab, Tab, Enter, Enter | "More" | closed | nothing |
| 12 | The certificate warning | Tab, Tab, Enter, Tab | "Report this site" | open | nothing |
| 13 | The certificate warning | Tab, Tab, Enter, Tab, Tab | "Open example.org anyway" | open | nothing |
| 14 | The certificate warning | Tab, Tab, Enter, Tab, Tab, Tab | "Go back" | open | nothing |
| 15 | The certificate warning | Tab, Tab, Enter, Shift+Tab | "Try again" | open | nothing |
| 16 | The certificate warning | Tab, Tab, Enter, Shift+Tab, Shift+Tab, Shift+Tab | "Open example.org anyway" | open | nothing |
| 17 | The certificate warning | Tab, Tab, Enter, Tab, Tab, Enter | "Open example.org anyway" | open | "Open example.org anyway" |
| 18 | The certificate warning, no way past | Tab, Tab, Enter, Tab, Tab | "Go back" | open | nothing |
| 19 | The certificate warning | Enter | "Go back" | closed | "Go back" |
| 20 | The certificate warning | Shift+Tab | "More" | closed | nothing |
| 21 | The page that asks | Tab | "Try again" |  | nothing |
| 22 | The page that asks | Tab, Tab, Enter | "Open http://example.org without encryption" |  | "Open http://example.org without encryption" |
| 23 | The page that asks | Tab, Tab, Tab | "Report this site" |  | nothing |
| 24 | The page that asks | Tab, Tab, Tab, Tab | "Go back" |  | nothing |
| 25 | The page that asks | Enter | "Go back" |  | "Go back" |
| 26 | The report page | Tab, Tab, Tab, Tab, Tab, Tab | "The report, in full" |  | nothing |
| 27 | The report page | Tab, Tab, Tab, Tab, Tab, Tab, Tab | "Copy the report" |  | nothing |
| 28 | The report page | Tab, Tab, Tab, Tab, Tab, Tab, Tab, Tab | "Open the public form" |  | nothing |
| 29 | The report page | Shift+Tab | "Open the public list of sites" |  | nothing |
| 30 | The report page, opened from About | Tab, Tab | "The report, in full" |  | nothing |
| 31 | The report page, opened from About | Tab, Tab, Tab, Tab, Tab | "Open the private form" |  | nothing |
| 32 | The report page, opened from About | Shift+Tab, Shift+Tab | "Open the public form" |  | nothing |
| 33 | The line for a kind of address | Shift+Tab | "Close" |  | nothing |
| 34 | The line for a kind of address | Space | "Copy the address" |  | "Copy the address" |
| 35 | A page for a load that failed | Shift+Tab | "Details" | closed | nothing |
| 36 | The page that asks | Shift+Tab | "Report this site" |  | nothing |
| 37 | The page that asks | Tab, Tab, Space | "Open http://example.org without encryption" |  | "Open http://example.org without encryption" |
| 38 | The report page | Tab, Tab, Tab, Tab, Tab, Tab, Tab, Enter | "Copy the report" |  | "Copy the report" |
| 39 | The report page | Shift+Tab, Space | "Open the public list of sites" |  | "Open the public list of sites" |
| 40 | The report page, opened from About | Shift+Tab, Enter | "Open the private form" |  | "Open the private form" |

Each run names where it has to end, and the model fails if it ends elsewhere.

## 13. What a screen reader is given

**NA1. Every control has a type and a name;** the table below gives them, in the terms of [the route for screen readers](../accessibility-route.md). A button's name is its words, with one exception: the line's "Close" has the name "Close this message", so that it says what it closes when it is reached by itself.

**NA2. No sentence is in unfocusable text alone.** In an application, text that is not a control is passed over by Tab. So each sentence of these screens is also the description of the page or of the control it belongs to, as [rule SA5 of the site button](site-button.md#10-what-a-screen-reader-announces) has it for the panel. The model works this out from the list of section 14: it fails if a sentence, a heading, a button or a status of that list is in no row of the table below, or in a row of the wrong type.

**NA3. What appears by itself is said once, and focus does not move.** The line, the start and the end of a load, and "Copied. Nothing was sent." are status messages: a "change in content that is not a change of context", which the W3C asks to be "presented to the user by assistive technologies without receiving focus".[2] A page of ours and a warning take the place of the page, and are read as a page is: their heading and their description when they appear.

**NA4. The report's text is read as a field.** It is a read-only field with the name "The report, in full". Its value changes as the person ticks, and those changes are not spoken: the person hears the report when they go to it, which the order of NK4 makes them do before they reach the button that copies it.

**NA5. The tab's title is the page's heading.** The one exception is the page for a crash: the tab keeps the name it had (issue #1378), and the heading is said by a live region. A page for a load that failed, either warning and the report page give the tab their heading as its title, so that a tab among many, and the list of windows that a screen reader reads out, say what is there: "This page could not be loaded", not the address and not nothing. The W3C asks that pages "have titles that describe topic or purpose".[2] The heading names the host where the page is about one, so the title needs no string of its own.

| Thing | Type | Name | Description, or what is said |
| --- | --- | --- | --- |
| The line, when it appears | `Status` |  | "This browser cannot play protected video yet." (the line's sentence, whichever it is; said once, and focus does not move) |
| "Copy the address", on the line for a kind of address | `Button` | "Copy the address" |  |
| After it is pressed | `Status` |  | "Copied." |
| The line's button "Close" | `Button` | "Close this message" | The one button whose name is longer than its words, so that it says what it closes |
| The reload button while a page loads | `Button` | "Stop" |  |
| A load starts | `Status` |  | "Loading example.org" |
| A load ends | `Status` |  | "Page loaded" |
| The person stops a load | `Status` |  | "Loading stopped" |
| A page for a load that failed, when it appears | `Document` | "The answer from example.org could not be read" | "The site answered, but not in a form that this browser understands. The fault may be this browser's." "If the page opens in another browser, report the site." (its heading is its name; what happened and what to try are its description) |
| "Try again" | `Button` | "Try again" |  |
| "Report this site" | `Button` | "Report this site" | It opens the report in a new tab and sends nothing (NR1) |
| "Details" | `Button` | "Details" | "What the browser's engine reported, in its own words:" (and whether it is open; the engine's words follow it as text that can be read and selected) |
| The certificate warning, when it appears | `Document` | "This browser could not check that this is really example.org" | "A site proves who it is with a certificate. The one that arrived could not be checked, so this may be another computer standing in for example.org, or the site may be set up wrongly." "Its certificate is not valid today: it runs from 3 March 2026 to 3 June 2026. This computer's clock says that today is 11 December 2026. If that is wrong, set the clock and try again." "Nothing of yours has been sent to it." (the reason is whichever applies) |
| "Go back" | `Button` | "Go back" |  |
| "More" | `Button` | "More" | "The certificate that arrived: issued to example.org, www.example.org, by Example Trust Services, valid from 3 March 2026 to 3 June 2026." (and whether it is open; the description is given once it is. The engine's words, where there are some, follow under their sentence as text that can be read and selected) |
| "Report this site", under "More" | `Button` | "Report this site" | "If example.org opens without a warning in another browser on this computer, report the site." |
| The button to go on | `Button` | "Open example.org anyway" | "If you go on, this browser accepts this certificate for example.org until you close the browser. Whoever is standing in for the site could read and change what you send and receive, passwords included." (with the words for the kind of window) |
| Where there is no way past: said when "More" opens | `Status` |  | "example.org has told browsers never to open it without a certificate that can be checked, so there is no way past this page." |
| The page that asks, when it appears | `Document` | "example.org could not be reached with encryption" | "This browser asked for https://example.org and got no answer. The site may have no encryption, or someone on the network may be blocking it." "You are asked because this browser is set to try encryption first." (whichever two apply) |
| Its third button | `Button` | "Open http://example.org without encryption" | "Without encryption, anyone on the network between you and this site can read and change what you send and receive." "If you open it, this browser goes on opening example.org without encryption until you close the browser." (with the words for the kind of window) |
| "Report this site", on the page that asks | `Button` | "Report this site" | "If https://example.org opens in another browser on this computer, report the site." |
| The report page | `Document` | "Report a site that does not work" | "Nothing on this page is sent anywhere. You make the report here, copy it, and post it yourself in a public form." "example.org is already on the public list of sites that do not work yet. You need not report it again." "You opened this from a private window. A report names the site you had open there." (the second only when the site is on the list, the third only from a private window) |
| The choices | `RadioGroup` | "What goes wrong?" | Each choice is a `RadioButton` with its words as its name |
| The description | `TextInput` | "Describe it, if you like" | "Leave out passwords, names and anything else that is private: the form is public." |
| The ticks | `Group` | "Add to the report" | Each tick is a `CheckBox` with its words as its name |
| The report's text | `MultilineTextInput` | "The report, in full" | "This is everything. Nothing is added when you copy it, and this browser keeps no copy." (read-only; its value is the report, and it changes without being said) |
| "Copy the report" | `Button` | "Copy the report" |  |
| After it is pressed | `Status` |  | "Copied. Nothing was sent." |
| "Open the public form" | `Button` | "Open the public form" | "This opens a page of code.example in a new tab, and sends it nothing of the report. To post there you need an account with it. What you post can be read by everyone, under your account's name." |
| "Open the public list of sites" | `Button` | "Open the public list of sites" | "The sites that are known not to work yet, and why. Opening it loads a page of code.example in a new tab." |
| "Open the private form" | `Button` | "Open the private form" | "If you have found a security problem, do not post it in the public form, where everyone can read it. Report it in the private form. That form is another page of code.example: it opens in a new tab, and it needs an account with it too." |

None of these was heard. The trial of the route for screen readers did not cover a page of ours, a status that is spoken, or a read-only field.

## 14. Every word

| Name | Words | Where | What it is |
| --- | --- | --- | --- |
| `line_video` | This browser cannot play protected video yet. | The line; the words are those of section 5.14 of the UX direction | text |
| `line_calls` | This browser cannot make calls yet. | The line | text |
| `line_screen` | This browser cannot share your screen yet. | The line | text |
| `line_pdf` | This browser cannot show PDF files yet. | The line | text |
| `line_scheme` | This browser cannot open `{kind}` addresses. | The line, when a page sends the tab to such an address; the Enter line of the address field, when the person types one (its rule S5) | text |
| `line_refused` | {site} turned this browser away when this version was made. | The line, for a site that the list in the browser names as refusing it | text |
| `line_refused_asked` | {site} turned this browser away when this version was made. Its owners have been asked to stop. | The same, once the list says that the site has been written to | text |
| `line_copy` | Copy the address | Button, on the line for a kind of address only | button |
| `line_copied` | Copied. | Said, and shown in the line, after that button is pressed | status |
| `line_close` | Close | Button, on every line | button |
| `line_close_name` | Close this message | That button's name for assistive tools, and its tooltip | label |
| `load_stop` | Stop | The reload button while a page loads: its name and tooltip | button |
| `load_status` | Loading {host} | Said once to a screen reader when a load starts | status |
| `load_done` | Page loaded | Said once when it ends | status |
| `load_stopped` | Loading stopped | Said when the person stops it | status |
| `fail_name_h` | {host} could not be found | Heading | heading |
| `fail_name_b` | The name {host} could not be looked up. It may be misspelt, or this computer may have no connection. | What happened | text |
| `fail_name_t` | Check the address for typing mistakes, and check that this computer is connected to a network. If the site opens in another browser on this computer, report the site. | What to try | text |
| `fail_offline_h` | This computer is not connected to a network | Heading | heading |
| `fail_offline_b` | No network was found, so nothing could be loaded. | What happened | text |
| `fail_offline_t` | Connect to a network, then try again. | What to try | text |
| `fail_connect_h` | {host} did not answer | Heading | heading |
| `fail_connect_b` | This browser asked {host} for the page and got no answer. The site may be down, or something on the network may be in the way. | What happened | text |
| `fail_connect_t` | Try again in a little while. If the site opens in another browser on this computer, report the site. | What to try | text |
| `fail_cut_h` | The connection to {host} broke off | Heading | heading |
| `fail_cut_b` | The connection ended before the page had arrived. | What happened | text |
| `fail_cut_t` | Try again. If it keeps happening here and not in another browser, report the site. | What to try | text |
| `fail_handshake_h` | The connection to {host} was cut off | Heading | heading |
| `fail_handshake_b` | The connection was cut off while encryption was being set up. | What happened | text |
| `fail_handshake_t` | Try again. If it keeps happening here and not in another browser, report the site. | What to try | text |
| `fail_redirect_h` | {host} kept sending this browser elsewhere | Heading | heading |
| `fail_redirect_b` | The site answered each request by pointing to another address, and never with a page. That is usually a fault of the site. | What happened | text |
| `fail_redirect_t` | Try again later. If it keeps happening here and not in another browser, report the site. | What to try | text |
| `fail_unreadable_h` | The answer from {host} could not be read | Heading | heading |
| `fail_unreadable_b` | The site answered, but not in a form that this browser understands. The fault may be this browser's. | What happened | text |
| `fail_unreadable_t` | If the page opens in another browser, report the site. | What to try | text |
| `fail_empty_h` | {host} answered with an error and no page | Heading | heading |
| `fail_empty_b` | The site's answer was the number {status}, and it sent nothing to show. | What happened, for a number with no row in section 5.3 | text |
| `fail_empty_b_means` | The site's answer was the number {status}, which means {meaning}, and it sent nothing to show. | What happened, for a number that has a row there | text |
| `fail_empty_t` | Check the address. If the page opens in another browser, report the site: some sites turn away browsers they do not know. | What to try | text |
| `fail_port_h` | This address cannot be opened | Heading | heading |
| `fail_port_b` | The address has :{port} after the name of the site. That is a port number which browsers do not connect to, because it is used for other things than web pages. | What happened | text |
| `fail_port_t` | Check the address. | What to try | text |
| `fail_file_h` | This file could not be opened | Heading | heading |
| `fail_file_b` | There is no file with this name in this folder, or this browser is not allowed to read it. | What happened | text |
| `fail_file_t` | Check the name of the file and of the folder. | What to try | text |
| `fail_crash_h` | This page stopped working | Heading | heading |
| `fail_crash_b` | The part of the browser that was showing this page has stopped. The fault is this browser's. | What happened | text |
| `fail_crash_t` | Try again. If it happens again on this page, report the site. | What to try | text |
| `fail_unknown_h` | This page could not be loaded | Heading | heading |
| `fail_unknown_b` | This browser could not tell why. | What happened | text |
| `fail_unknown_t` | Check the address, and check that this computer is connected to a network. Then try again. If it keeps happening here and not in another browser, report the site. | What to try | text |
| `mean_403` | that the site will not show this page to this browser or to you | The meaning of 403 | word |
| `mean_404` | that there is no page at this address | The meaning of 404 | word |
| `mean_410` | that the page has been taken away | The meaning of 410 | word |
| `mean_429` | that the site was asked too often | The meaning of 429 | word |
| `mean_5xx` | that something went wrong on the site's side | The meaning of 500 to 599 | word |
| `fail_try` | Try again | Button, on a page that could not be loaded and on both warnings | button |
| `fail_report` | Report this site | Button, on nine of the pages that could not be loaded, under "More" on the certificate warning and on the page that asks; it opens the report in a new tab and sends nothing | button |
| `fail_details` | Details | Button that opens and closes the engine's own words | button |
| `fail_details_note` | What the browser's engine reported, in its own words: | Above those words, behind "Details" and under "More" | text |
| `cert_h` | This browser could not check that this is really {host} | Heading | heading |
| `cert_b` | A site proves who it is with a certificate. The one that arrived could not be checked, so this may be another computer standing in for {host}, or the site may be set up wrongly. | What happened | text |
| `cert_dates` | Its certificate is not valid today: it runs from {from} to {until}. This computer's clock says that today is {today}. If that is wrong, set the clock and try again. | The reason, when the dates are the fault | text |
| `cert_name` | Its certificate was issued for another name: {names}. | The reason, when the name is the fault | text |
| `cert_self` | Its certificate was issued by the site itself, so nobody vouches for it. | The reason, for a certificate that a site made for itself | text |
| `cert_issuer` | Its certificate was issued by someone this computer does not know: {issuer}. | The reason, when the issuer is the fault | text |
| `cert_other` | Its certificate was refused. | The reason, when the engine gives no kind | text |
| `cert_nothing` | Nothing of yours has been sent to it. | Under the reason | text |
| `cert_back` | Go back | Button, the first and the one with focus; on both warnings | button |
| `cert_more` | More | Button that opens and closes the rest | button |
| `cert_details` | The certificate that arrived: issued to {names}, by {issuer}, valid from {from} to {until}. | Under "More" | text |
| `cert_report` | If {host} opens without a warning in another browser on this computer, report the site. | Under "More", above "Report this site" | text |
| `cert_go` | Open {host} anyway | Button, the last under "More", when going on is offered | button |
| `cert_go_note` | If you go on, this browser accepts this certificate for {host} {until}. Whoever is standing in for the site could read and change what you send and receive, passwords included. | Above that button | text |
| `cert_hsts` | {host} has told browsers never to open it without a certificate that can be checked, so there is no way past this page. | Under "More", in place of that button, when going on is not offered | text |
| `until_browser` | until you close the browser | How long a choice holds, in an ordinary window | word |
| `until_private` | until the last private window is closed | The same, in a private window | word |
| `http_h` | {host} could not be reached with encryption | Heading | heading |
| `http_b_none` | This browser asked for https://{host} and got no answer. The site may have no encryption, or someone on the network may be blocking it. | What happened, when nothing answered | text |
| `http_b_cert` | This browser asked for https://{host}, and the certificate that arrived could not be checked. The site may have no working encryption, or someone on the network may be standing in for it. | What happened, when a certificate arrived and could not be checked | text |
| `http_b_cut` | This browser asked for https://{host}, and the connection was cut off while encryption was being set up. Someone on the network may be blocking it. | What happened, when the connection was cut off while encryption was being set up | text |
| `http_why_typed` | You typed no http:// or https://, so this browser tried encryption first. | Why the person is asked, after a name typed without a scheme | text |
| `http_why_setting` | You are asked because this browser is set to try encryption first. | Why, where `connections.https_only` is on and the address began with http: | text |
| `http_risk` | Without encryption, anyone on the network between you and this site can read and change what you send and receive. | What going on means | text |
| `http_go` | Open http://{host} without encryption | Button, the third | button |
| `http_holds` | If you open it, this browser goes on opening {host} without encryption {until}. | The last sentence above the buttons | text |
| `http_report` | If https://{host} opens in another browser on this computer, report the site. | Above "Report this site" | text |
| `rep_title_site` | Report a site that does not work | Heading of the report page, for a site | heading |
| `rep_title_browser` | Report a problem with this browser | Heading, when it is opened from About or by its address | heading |
| `rep_intro` | Nothing on this page is sent anywhere. You make the report here, copy it, and post it yourself in a public form. | First sentence | text |
| `rep_known` | {site} is already on the public list of sites that do not work yet. You need not report it again. | Under the first sentence, when the list in the browser names the site | text |
| `rep_private_window` | You opened this from a private window. A report names the site you had open there. | Under the first sentence, when the report was opened from a private window | text |
| `rep_problem` | What goes wrong? | Label of the group of choices | label |
| `rep_p_blank` | The page stays blank or does not load | Choice, for a site | label |
| `rep_p_looks` | Part of the page is missing or looks wrong | Choice, for a site | label |
| `rep_p_dead` | Buttons, forms or menus do not respond | Choice, for a site | label |
| `rep_p_media` | Video or sound does not play | Choice, for a site | label |
| `rep_p_signin` | I cannot sign in | Choice, for a site | label |
| `rep_p_refused` | The site says that this browser is not supported | Choice, for a site | label |
| `rep_p_slow` | The page is very slow | Choice, for a site | label |
| `rep_p_other` | Something else | Choice, in both kinds of report | label |
| `rep_b_closed` | The browser closed by itself or stopped responding | Choice, for the browser | label |
| `rep_b_looks` | Something in the browser's own windows looks wrong or does not respond | Choice, for the browser | label |
| `rep_b_setting` | A setting does not do what its sentence says | Choice, for the browser | label |
| `rep_describe` | Describe it, if you like | Label of the text field | label |
| `rep_describe_note` | Leave out passwords, names and anything else that is private: the form is public. | Under the text field | text |
| `rep_add` | Add to the report | Label of the group of ticks | label |
| `rep_t_page` | The address of the page: its path stays, and what follows a ? or a # is left out | Tick | label |
| `rep_t_blocked` | The addresses that were blocked on this page, each without what follows a ? or a # | Tick, shown when something was blocked | label |
| `rep_t_lists` | The date of the blocker's lists in use | Tick, shown when the blocker has lists in use | label |
| `rep_t_asked` | What this page asked for and did not get | Tick, shown when there is such a thing | label |
| `rep_t_engine` | What the browser's engine reported, in its own words, with what follows a ? or a # left out of each address | Tick, shown when the engine reported something | label |
| `rep_text` | The report, in full | Label of the report's text | label |
| `rep_text_note` | This is everything. Nothing is added when you copy it, and this browser keeps no copy. | Under the report's text | text |
| `rep_copy` | Copy the report | Button | button |
| `rep_copied` | Copied. Nothing was sent. | Said, and shown beside the button, after it is pressed | status |
| `rep_form` | Open the public form | Button | button |
| `rep_form_note` | This opens a page of {form_host} in a new tab, and sends it nothing of the report. To post there you need an account with it. What you post can be read by everyone, under your account's name. | Above that button | text |
| `rep_list` | Open the public list of sites | Button, in a report about a site | button |
| `rep_list_note` | The sites that are known not to work yet, and why. Opening it loads a page of {form_host} in a new tab. | Above that button | text |
| `rep_security` | If you have found a security problem, do not post it in the public form, where everyone can read it. Report it in the private form. That form is another page of {form_host}: it opens in a new tab, and it needs an account with it too. | In a report about the browser | text |
| `rep_private` | Open the private form | Button under that sentence | button |
| `rt_head_site` | A site does not work | First line of a report about a site | report |
| `rt_head_browser` | A problem with the browser | First line of a report about the browser | report |
| `rt_site` | Site: {host} | Line of the report | report |
| `rt_problem` | Problem: {problem} | Line of the report | report |
| `rt_problem_none` | Problem: not said | The same, when no choice was made | report |
| `rt_description` | Description: {description} | Line of the report, when something was written | report |
| `rt_shown` | The browser showed: {sentence} | Line of the report, when a line of section 4, a page of ours or a warning was on screen in that tab | report |
| `rt_browser` | Browser: version {version}, {platform} | Line of the report | report |
| `rt_protection` | Protection: {mode}; cookies of embedded sites {cookies}; pages without encryption {http}; site data at close {close} | Line of the report | report |
| `rt_blocking` | Blocking on this site: {blocking} | Line of the report | report |
| `rt_page` | Page: {address} | Line of the report, when ticked | report |
| `rt_blocked` | Blocked on this page: {count} | Line of the report, when ticked; the addresses follow, one to a line | report |
| `rt_lists` | Blocker's lists: of {date} | Line of the report, when ticked | report |
| `rt_asked` | Asked for and not got: {kinds} | Line of the report, when ticked | report |
| `rt_engine` | The engine reported: {text} | Line of the report, when ticked | report |
| `rw_cookies_apart` | kept apart | In the line about protection, for `cookies.third_party` at `partitioned` | word |
| `rw_cookies_blocked` | blocked | The same, at `blocked` | word |
| `rw_cookies_allowed` | allowed | The same, where they are allowed, everywhere or for this site (#2390) | word |
| `rw_http_opened` | opened | In the same line, for `connections.https_only` off | word |
| `rw_http_asked` | asked about | The same, on | word |
| `rw_close_kept` | kept | In the same line, for `site_data.clear_on_close` off | word |
| `rw_close_deleted` | deleted | The same, on | word |
| `rw_block_on` | on | In the line about blocking | word |
| `rw_block_off_site` | off for this site | The same, where the person turned it off for the site | word |
| `rw_block_off_all` | off for all sites | The same, where it is turned off in Settings | word |
| `rw_block_broken` | not working | The same, where the blocker's lists could not be loaded | word |
| `rw_requests_one` | 1 request | In the line about what was blocked | word |
| `rw_requests` | {n} requests | The same, for more than one | word |
| `rw_more` | and {n} more that are not listed | Last line of the blocked addresses, beyond 200; the site button's words | word |
| `rw_unreadable` | (an address that could not be read) | In the place of an address that the browser cannot take apart | word |

One hundred and fifty-two strings. A word in braces is filled in when the sentence is shown. The last column says what each string is; a "word" is filled into another string. Three places use words that other specifications own, and they are not in this table: "Site not working?" and its two steps ([the site button](site-button.md#56-site-not-working)), the sentences of the site button's panel for the kinds "failed" and "unverified" ([its section 4.2](site-button.md#42-the-words-about-the-connection)), and "Report a problem" with its sentence in Settings ([settings](settings.md#57-about)).

## 15. Tests

None of these could be run when this document was written, and the model stood in for the first (it is deleted since issue #291, and what follows about it is what it was). A second script in the model's folder broke the model on purpose, once for each of 415 faults, and said how each was noticed. 376 are noticed by a check of the examples, and 12 because the broken model stops with an error. 27 are noticed only because the output is no longer the recorded one, which notices any change at all and so proves less: they change a word or a cell of a table that the examples print and do not check. None passes. That number was reached in three rounds, and the first two say more about the checks than the last. The first draft had 90 faults, all noticed. A second reader then broke the model in 188 further ways, of which 168 passed; the examples were written again. The same reader then tried 70 more, of which 44 passed; the checks for those were added, and five things that the reader's faults showed to be wrong in the model itself were put right. Nobody has tried a fourth time, so "none passes" means none of the faults that were thought of.

**NT1. The tables of this document as unit tests.** The rows of sections 4.3, 5.2, 5.3, 6.2, 7.2, 7.3, 9.4, 9.5 and 12.3, against the browser's own functions: which line, which page, which warning, what happens to a navigation, the text of a report, a shortened address. Every string of section 14 is in the text module under its name.

**NT2. Nothing is sent without a click.** With the network watched from outside the program, as in the check of the start pages ([docs/shell.md](../../shell.md#the-new-tab-page-and-the-welcome-page)): open the report page from each of its four ways in; choose, write, tick every part, select and copy. No connection is opened and no name is looked up. Then press each of the three buttons that open a page: one connection each, to the one host, for the one fixed address, and the request holds no part of the report. Close the report page and look through the profile: nothing of the report is in it.

**NT3. What is copied is what is shown.** For several pages and every set of ticks, the clipboard after "Copy the report" holds exactly the text of the report field.

**NT4. A page of ours for each failure.** Against a test server on the test machine that refuses, hangs up half way, points in circles, answers with rubbish, and answers 404 with nothing: the right page each time, with its buttons, and "Try again" asks the server again. No page of ours is blank, and none shows the engine's words outside "Details".

**NT5. The certificate warning.** Against test servers with a certificate that has run out, one for another name and one that the server issued to itself: the warning, with focus on "Go back". Enter goes back. After "Open … anyway" the page loads, the site button shows "Not secure", and a restart of the browser brings the warning again; in a private window, so does closing the last private window. For a host that has asked always to be reached with encryption there is no such button. Nothing is written to the profile by going on.

**NT6. Without encryption.** The rows of section 7.2 against a test server that answers only without encryption: nothing reaches the server without encryption before the person has pressed "Open http://… without encryption"; after it, the page loads, and no try with encryption is made for that host again; a second host of the same site asks again; a private window asks again, and asks once more after the last private window was closed; after a restart the browser asks again. A server that takes the connection and never answers brings the page after ten seconds. An address on `localhost` is never asked about. For a host that has asked always to be reached with encryption, no address, no setting and no earlier answer brings the page that asks, and nothing reaches it without encryption (NH8).

**NT7. The line.** A test page that asks whether protected video is supported shows no line; one that is handed protected video shows it once; closing it and loading the page again shows none; another site shows it, and so does a private window, until it is closed there. "Copy the address" puts the whole address on the clipboard. The line never has focus after it appears, F6 and Tab reach it, and after "Close" or Escape focus is in the page.

**NT8. Keyboard and names.** The runs of section 12.3 in the window, where a run that goes round in the model goes on into the toolbar instead (NK2). Each page of ours gives the tab its heading as its title (NA5). Every control of section 13 is in the accessibility tree with its type, its name and its description.

**NT9. Release checks.** A release fails if a string of section 14 is shown by a screen whose facts the engine cannot yet give (NV3); if the copy of the list in the build is not the unfixed rows of the public list at the commit that was built; if one of the three addresses of NW2 is not on the one host; or if the build is one that starts with certificate checking switched off (NC8).

## 16. What this needs from the engine and the window

The code was read on `dev` at commit `1109a329f3`, on 11 December 2026. `dev` then moved to `76d9c2cb53`. Of the files named below, that changed one, `components/config/prefs.rs`, and the settings named from it were looked up again there. The code was read, not run, and only the files named were looked at, so "not found" means not found there.

| Needed for | What was found | What is missing |
| --- | --- | --- |
| NP1: a page of ours when a load fails | The engine draws a page of its own from one of three files that the embedder supplies, `neterror.html`, `badcert.html` and `crash.html` (`Resource::NetErrorHTML` and its neighbours in `components/shared/embedder/resources.rs`; chosen in `components/script/dom/servoparser/mod.rs`; the files are in `components/default-resources/resources/`). The first reads "Could not load the requested page:" and the engine's text. The window shows that page as it is ([docs/shell.md](../../shell.md#what-is-there-and-what-is-not), "the engine's own error page is shown") | A way for the window to show a page of its own in the place of the document, or pages in those three files that keep every rule of sections 5 and 6, NP8 above all: that no site's page can bring them up or press their buttons |
| NP7: which failure it was | The window is not told that a load failed. `LoadStatus` in `components/shared/embedder/lib.rs` has `Started`, `HeadParsed`, `Complete` and `Stopped`, and `WebViewDelegate` in `components/servo/webview_delegate.rs` has no notification for a failure. The headless program finds the engine's page by its title and its first words (`LOAD_ERROR_SCRIPT` in `preck/headless/src/webdriver.rs`). Most failed connections are one error, `HttpError`, with the HTTP library's text (`from_hyper_error` in `components/shared/net/lib.rs`) | A notification with the kind of failure: a name that was not found, no network, no answer, a connection that broke off; and the number of an answer that came with no page (NP6) |
| NC1 to NC6: the certificate warning | A certificate that cannot be checked is the error `SslValidation`, with the library's text and the certificate. **The engine's page for it has a button "Allow certificate temporarily"**, which posts to an address inside the engine (`handle_allowcert_request` in `components/net/fetch/methods.rs`) and adds the certificate to `CertificateErrorOverrideManager` in `components/net/connector.rs`, kept in memory. So the window as it is today already offers a way past, on the first screen and beside "Go back (recommended)", for every site | The kind of failure (dates, name, issuer); the certificate's names, issuer and dates for the window; whether the host has asked always to be reached with encryption (`HstsList::is_host_secure` in `components/net/hsts.rs` knows, and the window cannot ask); adding and removing an exception from the window, for one host; asking for which hosts one holds, which the site button needs (NC5); and no way past on the engine's own page (NC3, NC4) |
| NH2, NH3: trying encryption first | `apply_hsts_rules` in `components/net/hsts.rs` upgrades an `http:` address for hosts that asked for it, and, when the setting `network_enforce_tls_enabled` is on, for every host but this computer and names that end in `.onion`. The setting is off by default | Telling the window when the upgraded try fails, so that it can ask; an answer for one host; the hosts of NH5, which are more than the engine's setting leaves out. [The first-run screen](../first-run.md#14-what-this-needs-from-the-browsers-engine-and-the-window) lists the same gap for its setting |
| NH8: nothing without encryption for a site that asked always for it | The upgrade of the row above, for hosts that asked for it | Not established: what the window is told when the upgraded try fails, and that the engine's own page for that failure offers nothing without encryption |
| NH9: a form waits for the answer | Not looked at | Holding a form that was sent until the person has agreed, and sending it once |
| NH10: the parts of a page | The engine has functions for the web's rule on mixed content, `should_request_be_blocked_as_mixed_content` and `should_upgrade_mixed_content_request` in `components/net/fetch/methods.rs`. They were read by name, not followed | Not established: what the engine does with the parts of a page that itself came without encryption when its own setting upgrades every request |
| NM7: that a page needs something the browser lacks | Calls are switched off (`dom_webrtc_enabled` in `components/config/prefs.rs`), so a page finds no such feature. For protected video, permission prompts found nothing in `components/script/dom`; a search for `MediaKeys` there on this commit found nothing either | A signal to the window that a page used a named thing the browser lacks, apart from a page asking whether it is there |
| NM7: that the tab was sent to a PDF file | Not looked at | How the window learns that the tab's own document is a file the engine cannot show, and that the tab stays on the page it was on |
| NP3: "Try again" | `WebView::reload` in `components/servo/webview.rs` | Not looked at: what it does with an address that was asked for by sending a form |
| NM8: a page sends the tab to an address the browser cannot open | `WebViewDelegate::request_navigation` hands the window an address before a navigation and lets it refuse. An address of a kind the engine cannot load ends as the error `UnsupportedScheme` and the engine's page | Not established: whether the window is asked before a navigation to such an address. If it is, it can refuse and show the line |
| NG1: Stop | Built (issue #826): `WebView::stop` and `WebView::pending_load_url`, and the button and Escape of [docs/shell.md](../../shell.md) | Nothing |
| NG4: a page that is busy | Not found | A signal that a page has not answered for some time, and a call that stops its scripts |
| "This page stopped working" | `WebViewDelegate::notify_crashed` tells the window, with a reason and a trace; the engine's file for it, `crash.html`, says that the engine crashed and puts the engine's details of the crash on the page | The details must not be on the page: what a crash leaves behind belongs to #177's report and to nothing else (NR12) |
| NR3: what a report takes from the tab | The address and the title reach the window (`notify_url_changed`, `notify_page_title_changed`) | The rest is the window's own: the site button's state and list, the settings, the version |
| The report page, the line, the copy of the list | Nothing needed from the engine: they are drawn by the window, like the new tab page | The window has none of them yet |

## 17. Settings this specification needs

It needs no new setting. `connections.https_only` is the first-run screen's and `accessibility.motion` the settings'. There is no setting for the line, for the pages of section 5, for the warnings, or for reports: none of them is something a person turns on or off.

Kept in memory and never written to the profile, each for one kind of window. What the ordinary windows kept ends when the browser is closed; what the private windows kept ends when the last private window is closed:

| Kept | Why |
| --- | --- |
| Which lines the person closed, by site name and kind of window | NM6 |
| The certificates the person chose to go on with, each for one host | NC5 |
| The hosts for which the person agreed to go on without encryption | NH4 |

Written into the build, and the same for every copy of a version: the three addresses of NW2 and the copy of the public list (NL6).

## 18. For the owner, and for the legal counsel

**No decision is needed to merge this document.** Five things are the owner's to know.

1. **Reports need a reader.** Every rule of section 11 begins with someone opening a site and seeing the fault. That is somebody's time, each week, for as long as the browser exists. The team's agents can read the form, try a site and propose a row; a row about a site that refuses the browser, and the letter to that site, should have a person behind them (note 3).
2. **Going on past a certificate warning is offered** ([section 6.4](#64-why-going-on-is-offered)). The site button's specification left the decision here and called "no" the safer answer. This document takes "yes", with three limits: behind a second step, for one host and one certificate until the browser is closed or, in a private window, until the last private window is closed, and never for a site that has asked always to be reached with encryption. If the owner prefers "no", section 6.4 lists what goes with the button.
3. **The roadmap's "contacted and listed publicly" means letters and a public statement about named sites.** The roadmap commits to both. The letter is from the project, so someone signs it. What the list may say about a site, and what has to be checked first, is question 3 below.
4. **The way to report leaves people out** ([section 10.3](#103-who-is-left-out)): it needs an account with the service that hosts the source, and everything posted is public. A way that needs neither needs a host of the makers and someone who reads what arrives. That is one more reason for the host of [note 1 of section 15 of own requests](../own-requests.md#15-for-the-owner-and-for-the-lawyer), and until there is one, the report page says plainly what posting means.
5. **The engine's own page lets anyone past a certificate warning today** ([section 16](#16-what-this-needs-from-the-engine-and-the-window)), on the first screen, for every site. That is in the test download as it stands. It is not a decision for the owner; it is [follow-up 2](#19-proposed-follow-ups), and it is named here because it is the one finding of this document about what the window does now.

**Questions for the legal counsel.** They are questions. This document does not answer them, and gives no reasons of law. They are the author's guesses at what has to be settled, and there may be others.

| # | Question | Waits for it |
| --- | --- | --- |
| 1 | The browser sends no report; the person posts one, on a service of a third party, under their own account. Does the privacy notice have to say anything about the report page, and if so, what facts does it need? | The notice (#172); [the facts of section 11.1 of own requests](../own-requests.md#111-the-facts) |
| 2 | What must the public form itself say to a person before they post: that the post is public, who can read it, how it is taken down? | The public form ([follow-up 3](#19-proposed-follow-ups)) |
| 3 | The public list names sites, and says of some that they refuse this browser by name. What has to be seen and kept before a row may say so, and how must a row be worded? | NL2, NL7; the first row of that kind |
| 4 | The project writes to the owners of a site that refuses the browser. Is there anything such a letter must or must not say? | NL4 |
| 5 | Before the browser itself sends a report to a host of the makers (NW8): what does the person have to be told and asked, how long may a report be kept, and how does a person have one deleted? Are the answers the same as for crash reports (#177)? | NW8 |
| 6 | The copy of the list inside the browser says of a site, to the person who visits it, that it "turned this browser away when this version was made". Does that sentence need anything that the public list does not? | The strings `line_refused` and `line_refused_asked` |

## 19. Proposed follow-ups

None has been filed.

1. **The window, first step:** the page "unknown" of section 5 in the place of the engine's sentence, with "Try again" and the engine's words behind "Details". It claims nothing that the engine cannot back (NV3). It needs two things of section 16: that the window is told that a load failed, and a way to show a page of the window's own in its place.
2. **The engine:** the gaps of section 16. First among them: no way past a certificate warning on the engine's own page; then telling the window that a load failed and why; the certificate's kind of failure and its fields; whether a host has asked always to be reached with encryption; a call that stops a load. Issue #249 asks the engine to tell the window more about each request, and could carry the failures of the tab's own document too.
3. **The public form:** a form in the repository with the fields of section 9.2, a label for reports of sites and one for the browser itself, the sentence that the post is public, and the link to the private form for security problems. Its words wait for question 2.
4. **The public list:** the file of NL1 with its seven columns; the step of a build that makes the copy (NL6); and the check of NT9.
5. **For the site button's specification:** its rule SC2 says "if #77 offers that" of going on past a warning, and note 3 of its section 14 calls the decision open: it is taken (NC3). Its rule SC1 lets an `https:` address be taken as checked only while the browser offers no way past a warning, which it now does (NC5). Its section 5.6 can say what step 2 opens (NR1); the words of step 2, "Tell us about it", are the UX direction's, and the person now tells the makers by posting, not through the browser. Its rule SL7 can say that the list goes into a report shortened, and only if ticked (NR3, NR4).
6. **For the specification of settings:** rule EB6 and follow-up 2 are answered (NR9). A sentence for its section 6.5, where a search matches no setting: "This browser does not yet warn you about dangerous sites.", for the words dangerous, phishing, malware and safe browsing (NX1). No list of sites for `connections.https_only` (NH4). Its row for "Report a problem" says "A report goes out only when you send it"; the browser sends none (NW7), so the row can say that the person posts it.
7. **For the address field's specification:** its follow-up 7 is answered: the sentence of S5 stands (NM8), and section 7 is the page that offers `http://`. One thing is put to it: row a of its rule S8 loads a numeric address with `http://` although the person typed no scheme, so in User-friendly a public numeric address is opened without encryption and without a question (NH2).
8. **For the first-run screen's specification:** its follow-up 4 is answered (NH2, NH4, NH5, NH7).
9. **For permission prompts:** its follow-up 4 is answered ([section 8.2](#82-what-gets-no-message), NR4, section 4.2).
10. **For the UX direction:** its section 5.12 calls its table "the complete list of times the browser speaks first", and the table lacks the line of section 5.14, the page for a load that failed and the page that asks before a page is opened without encryption. Its section 5.14 gives a site that refuses the browser by name a line "with a way to report it"; the line can be shown only for a site that is already known, and then carries no way to report (NM2, NM9).
11. **For the specification of own requests:** the row of its section 3.3 for a report can now say that the browser sends it to nobody, and that a button that sends one is a change under NW8.
12. **For the blocker's lists:** its follow-up 11 is answered (NR4, NX2, NX3).
13. **For #177, crash reports:** NR12, from the other side: the question after a crash offers no report of a site, and the engine's page for a crashed tab must not show the trace.
14. **For #81, the usability test:** whether people understand that nothing is sent until they post; whether they find the way from the report page to the form and back; whether "Go back" is what they press on a warning, and whether "More" is found by those who need it; whether a list of sites that are always opened without encryption is missed (NH4); whether the line is read or closed unread.
15. **For #73, commands and keys:** a command for "Report this site", so that it can be reached by name and given a key. And what Reload does with an address that was asked for by sending a form, which "Try again" follows (NP3).
16. **For the welcome page:** its fourth sentence says that some sites will not work yet and how to report one ([section 5.13 of the UX direction](../ux-direction.md#513-first-run)); it should point at the site button, and must not be shipped before the report page exists.
17. **For the roadmap:** "Sites that block it are contacted and listed publicly" can name the file once it exists.
18. **The specification of downloads,** which has no issue: what becomes of a PDF file that the tab was sent to, beside the line of section 4.2.
19. **For the legal counsel:** the six questions of section 18.
20. **Delete the model** in `docs/design/ux/broken-site/model/` when the unit tests of NT1 exist. *Done by issue #291: the unit tests of `preck/shell/src/broken/` and `preck/shell/src/strings/broken/tests.rs` hold the tables of sections 4.2, 4.3, 5.2 to 5.4, 6.2, 7.2, 7.3, 9.4, 9.5 and 12.3, and the 152 strings of section 14, and the model is deleted. The tables of the report page and of what a screen reader is given (sections 9.3 and 13) are in the window's own tests as far as the window has them: the report page itself is the next pull request of that issue.*

## 20. Assumptions and limits

- **Nothing here has been built, and nobody has used it.** There is no report page, no public form, no public list and no host. The tables of sections 3, 4.2, 4.3, 5.2, 5.3, 5.4, 6.2, 7.2, 7.3, 9.2, 9.5, 10.2, 11.2, 11.3, 11.4, 12.2, 12.3, 13 and 14, the four reports and the drawings come from a model in another language than the browser's.
- **This document is not legal advice, and contains no legal text.** The questions of section 18 are the author's guesses at what the legal counsel will want to settle. The counsel was not asked while this was written.
- **The engine's code was read, not run** (section 16), at one commit, and one file of it again at a later one. That the engine's own certificate page lets a person past was read in its file and its handler; the button was not pressed.
- **No browser was run for this document.** What others do is taken from their makers' pages, read on 11 December 2026, and from [the record of 10 December 2026](observations.md) where the text says "(seen)". A statement about another browser is a statement about that day.
- **The sources are of different ages.** Nielsen's ten rules are dated April 1994 and were last reviewed in January 2024,[1] and his text on waiting is from 1993.[3] The standard for sites that ask always to be reached with encryption is of November 2012,[10] and Vivaldi's account of December 2019.[4] The W3C's guidelines are the Recommendation of December 2024,[2] and Chrome's announcement is of October 2025.[12] The help pages bear no date that was relied on.
- **Some quotations under "Sources" are parts of sentences:** the W3C's definition of a status message and its words on what moves,[2] and Nielsen's on delays of more than a second.[3]
- **Three help pages of Mozilla were read through an extractor that leaves parts of a page out.** They are the pages on reporting a site,[5] on certificate warnings[9] and on HTTPS-Only Mode.[11] Every sentence quoted from them is in the part that was read.
- **That the repository's form asks a visitor to sign in** was found by one request without cookies on 11 December 2026 (NW4). The service can change that.
- **Judgements, not findings:** the form of the line's sentence and its order (NM1, NM4); that a closed line stays closed until the browser is closed, or the last private window (NM6); that the line goes with its document (NM5); five seconds (NM7); that the line has no button but "Close", and "Copy the address" for a kind of address (NM9); eleven pages and, since NP9, a twelfth, and which nine have the report button (NP4); five meanings of numbers (NP6); the order of the reasons on the certificate warning (NC6); that going on past a certificate warning is offered, and its three limits (section 6.4); until the browser is closed, or the last private window, for a certificate and for a page without encryption, and that no try with encryption is made while an answer holds (NC5, NH4); that the parts of a page are not asked about (NH10); which characters are taken out of what a person writes (NR7); ten seconds for the try with encryption (NH2); the hosts that are never asked about (NH5); that a certificate failure after an `http:` address leads to the page that asks (NH6); no words for a slow page (NG3); the six lines that are always in a report and the five ticks (NR4); shortening every address and keeping the path (NR6); 1,000 characters and 200 addresses (NR7, NR4); eight choices and four; that the form is not filled from its address (NW3); the columns, causes and states of the list (NL2); that a row needs someone who has seen the fault (NL3); and every word of section 14.
- **The local network is trusted more than it may deserve** (NH5). On a network that someone else controls, an address such as `http://192.168.1.1/` can be answered by anyone on it. The page is marked "Not secure"; the browser does not ask.
- **An answer with nothing in it shows an empty page** until the engine tells the window of it (NP7), which is the blank that NP1 rules out.
- **"Yet" rests on a proposal for two of the four sentences.** Calls and screen sharing are in a phase that the roadmap marks as proposed, and PDF files are in no phase; the sentences say "yet" all the same, since the roadmap names all of them as things to come.
- **An address in the engine's words is found by its form** (NR7). One that the engine wrote without a scheme would stay whole.
- **A page of ours has no title of its own words** (NA5): the heading is used, and whether that reads well in a narrow tab was not tried.
- **A page that hangs shows nothing** until the engine can say that a page is busy (NG4). With scripts as slow as they are before phase 3, that will be met often.
- **A site can tell what the line tells the person:** that this browser lacks calls or protected video. Nothing here hides it, and nothing here adds to it.
- **The copy of the list ages with the version** (NL6). A site that stopped refusing the browser last week is still named until the next version; the line says "when this version was made" for that reason, and can be closed. It can also be untrue for one person from the first day, if a site turns away some copies of the browser and not others.
- **The words "another browser"** stand in seven sentences of section 5 and in one each of sections 6 and 7. They ask the person to compare, and name no browser. Whether a browser should send its users elsewhere at all, even so, is the owner's tone of voice to set.
- **A path can hold something private** (NR6). The report keeps the path of the page's address when the person ticks it. The tick says so and the report shows it, and nothing else guards it.
- **Addresses that are neither public nor of a range of section 7.3,** such as `0.0.0.0` or an IPv4 address written inside an IPv6 one, count as public, so the person is asked about them. That errs on the side of asking.
- **The model's checks have limits of their own,** which its README lists. 27 of its 415 faults are noticed only because the output changed, and two rounds of a second reader's faults found checks that could not fail; a third round would probably find more.
- **The sentences in quotation marks in section 13** are what a screen reader is expected to be given. None was heard.
- **The made-up values** are the names that end in `.example`, the host `code.example` and its three addresses, version 1.4.2, the kind of computer, the certificate and its dates, the lists' date, and the rows and issue numbers of the list.

## Sources

Each was fetched on 11 December 2026. Under each source stand the sentences this document relies on, copied from the page and compared with the page's text by a program. That check shows the sentence was on the page. Whether it supports what is said here is the author's reading.

<!-- sources: generated from the ledger -->

- [1] https://www.nngroup.com/articles/ten-usability-heuristics — Nielsen Norman Group: 10 Usability Heuristics for User Interface Design
  - "Error messages should be expressed in plain language (no error codes), precisely indicate the problem, and constructively suggest a solution."
  - "The design should always keep users informed about what is going on, through appropriate feedback within a reasonable amount of time."
- [2] https://www.w3.org/TR/WCAG22 — W3C: Web Content Accessibility Guidelines (WCAG) 2.2
  - "In content implemented using markup languages, status messages can be programmatically determined through role or properties such that they can be presented to the user by assistive technologies without receiving focus."
  - "change in content that is not a change of context, and that provides information to the user on the success or results of an action, on the waiting state of an application, on the progress of a process, or on the existence of errors"
  - "there is a mechanism for the user to pause, stop, or hide it"
  - "For each time limit that is set by the content, at least one of the following is true:"
  - "If a web page can be navigated sequentially and the navigation sequences affect meaning or operation, focusable components receive focus in an order that preserves meaning and operability."
  - "Web pages have titles that describe topic or purpose."
- [3] https://www.nngroup.com/articles/response-times-3-important-limits — Nielsen Norman Group: Response Times: The 3 Important Limits
  - "10 seconds is about the limit for keeping the user's attention focused on the dialogue."
  - "For delays of more than 1 second, indicate to the user that the computer is working on the problem"
  - "As a rule of thumb, percent-done progress indicators should be used for operations taking more than about 10 seconds."
- [4] https://vivaldi.com/blog/user-agent-changes — Vivaldi: User Agent Changes
  - "Vivaldi is frequently blocked, shown alternate (incorrect) versions of a website or spurious warnings are displayed, based solely on the User Agent."
  - "We also often encounter websites that block the exact string “Vivaldi”, with no contact or warning to us."
  - "When this happens and error messages are displayed, or intentionally invalid copies of the website are sent our way, users typically assume Vivaldi has an issue, and even sometimes struggle to comprehend that anyone would target us."
  - "Every other site will get a User Agent that appears to be identical to Chrome."
  - "For the next release of Vivaldi, we have decided to try something different."
- [5] https://support.mozilla.org/en-US/kb/report-breakage-due-blocking — Mozilla Support: How do I report a broken site in Firefox desktop?
  - "To ensure your privacy, the reporting tool allows you to edit the URL before reporting, enabling you to remove any personal information from the URL."
  - "uuid: A single-use Unique User ID that helps us identify the specific report in our data pipeline."
  - "This is not tied to your Firefox profile in any way and cannot be used to identify you."
  - "Graphics (GPU model, version and rendering capabilities)"
  - "Security settings (Any antivirus software, antispyware or firewalls installed)"
  - "As part of this issue resolution, Mozilla may file a bug in our Bugzilla tool to help engineers diagnose and fix the issues identified; as a public platform, the submitted URLs within Bugzilla are publicly visible, but each submission is first manually reviewed to remove any identifiable information."
- [6] https://brave.com/shields — Brave: Brave Shields
  - "If the site then works as expected, click the “Report a broken site” button so our developers can investigate and try to fix the broken functionality for other users."
- [7] https://webcompat.com/about — webcompat.com: About
  - "One member of our community tries to reproduce the issue."
  - "If the issue is caused by incompatible code, the community tries to contact the site owner or company behind it and suggest a fix."
- [8] https://docs.github.com/en/issues/tracking-your-work-with-issues/using-issues/creating-an-issue — GitHub Docs: Creating an issue
  - "You can use query parameters to open issues."
  - "If you create a URL that exceeds the server limit, the URL will return a 414 URI Too Long error page."
- [9] https://support.mozilla.org/en-US/kb/what-does-your-connection-is-not-secure-mean — Mozilla Support: What do the security warning codes mean?
  - "Self-signed certificates make your data safe from eavesdroppers, but say nothing about who the recipient of the data is."
  - "This is common for intranet websites that aren't available publicly, and you may bypass the warning for such sites."
  - "On sites where the certificate cannot be validated, you might be given the option to add an exception."
  - "An invalid certificate can be an indication of a web page that will defraud you or steal your identity."
- [10] https://www.rfc-editor.org/rfc/rfc6797 — RFC 6797: HTTP Strict Transport Security (HSTS)
  - "This means that the user should not be presented with a dialog giving her the option to proceed."
  - "If a web application issues an HSTS Policy, then it is implicitly opting into the "no user recourse" approach, whereby all certificate errors or warnings cause a connection termination, with no chance to "fool" users into making the wrong decision and compromising themselves."
- [11] https://support.mozilla.org/en-US/kb/https-only-prefs — Mozilla Support: HTTPS-Only Mode in Firefox
  - "If HTTPS-Only Mode is enabled and an HTTPS version of a site is not available, you will see a Secure Site Not Available page."
  - "HTTPS-Only Mode will be turned off temporarily for that site."
  - "Exceptions can be applied temporarily for a single browsing session, or permanently."
- [12] https://security.googleblog.com/2025/10/https-by-default.html — Google Security Blog: HTTPS by default
  - "This means Chrome will ask for the user's permission before the first access to any public site without HTTPS."
  - "The graph above includes both those to public sites, such as example.com, and navigations to private sites, such as local IP addresses like 192.168.0.1, single-label hostnames, and shortlinks like intranet/."
  - "HTTP on private sites can only be abused by an attacker also on your local network, like on your home wifi or in a corporate network."
  - "When links don't use HTTPS, an attacker can hijack the navigation and force Chrome users to load arbitrary, attacker-controlled resources, and expose the user to malware, targeted exploitation, or social engineering attacks."
  - "In recognition of the reduced risk HTTP to private sites represents, last year we introduced a variant of “Always Use Secure Connections” for public sites only."
- [13] https://support.google.com/chrome/answer/99020 — Google Chrome Help: Manage warnings about unsafe sites
  - "To protect you from unsafe websites, Google Safe Browsing maintains a list of websites that might put you at risk for malware, abusive extensions, phishing, malicious and intrusive ads, and social engineering attacks."
  - "If you understand the risks to your security, you can visit a page that shows a warning. This isn't recommended."
- [14] https://support.google.com/chrome/answer/6098869 — Google Chrome Help: Fix connection and loading errors in Chrome
  - "Make sure that the website address doesn’t have any mistakes in the URL."
  - "If the issue affects multiple websites, check your internet connection."

<!-- sources: end -->
