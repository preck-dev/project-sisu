<!-- Copyright (c) Preck.Dev

     This Source Code Form is subject to the terms of the Mozilla Public
     License, v. 2.0. If a copy of the MPL was not distributed with this
     file, You can obtain one at https://mozilla.org/MPL/2.0/. -->

# Specification: the requests the browser makes on its own: update checks and the blocker's lists

- **Status:** the specification since its pull request (#209) was merged on 11 December 2026; changed three times since (see "Changed", "Changed again" and "Changed with the updater" below)
- **Date:** 11 December 2026
- **Changed:** 11 December 2026, after the legal review of the questions that this document puts to a lawyer (#176). Issue [#233](https://github.com/Preckster/project-sisu/issues/233) asks for ten changes. They are listed under [Changed after the legal review](#changed-after-the-legal-review), and each is marked "(changed after the legal review)" where it stands
- **Changed again:** 11 December 2026, with [the specification of the blocker's lists](blocker-lists.md). Rule UV6 now says that the lists file is a file of its own in the package: issue [#252](https://github.com/Preckster/project-sisu/issues/252) asks for it after the legal review of #222's questions, and the place is marked "(changed after the legal review of the blocker's lists, #252)", as are one sentence in rule UV7 and one in note 4 of section 15. Two notes under the tables of sections 3.2 and 6.3 and one sentence in rule UW1 take up follow-up 13 of that specification, and are marked "(changed with the blocker's lists, #222)"
- **Changed with the updater:** 16 December 2026, with [the specification of the updater](updater.md) (issue [#221](https://github.com/Preckster/project-sisu/issues/221)), which takes up follow-up 5. Rules UC9, UV8 and UL3, the note under the example of section 6.1 and follow-up 5 now point to it, and each place is marked "(changed with the updater, #221)". No rule of this document says anything else than it did. What that specification asks of this one is [its follow-up 1](updater.md#20-proposed-follow-ups), which is not yet taken up here
- **Issue:** [#176](https://github.com/Preckster/project-sisu/issues/176)
- **Builds on:** [the specification of the first-run screen](first-run.md), rules FR2, FR9, FR11, FP2, FP3 and FX5 and sections 5.4 and 7.2; [the UX direction](ux-direction.md), principles 3, 4 and 7 and sections 5.9 and 5.12; [the roadmap's privacy commitments](../../ROADMAP.md#privacy-commitments) and the row on update checks in [its compliance table](../../ROADMAP.md#compliance); and [the specification of the site button](ux/site-button.md), section 6.2 and its follow-up 3
- **Touches:** #172 (the privacy notice and the terms), #79 (settings), #78 (the welcome page), #177 (crash reports), #81 (the usability test), and the blocker, the updater and the installer, which have no issue yet

The browser tells people that it sends nothing about them to its makers. Whether that is true depends on the requests the browser makes without being asked: to learn that there is a newer version, and to bring the blocker's lists up to date. Until now no document said what those requests are. This one does. It lists every request that the browser makes on its own, says what each contains down to the byte, when it is made and to which host, what that host and others can still learn, how each is switched off, and how a test shows that a request carries no identifier. Each rule has a short name (UR1, UC3, UW2 and so on) so that code, tests and review comments can point at it. The names begin with U so that they cannot be confused with the rules of the other specifications.

**It contains no legal text and no reasons of law.** The legal review of the first-run screen (#172) asked for this specification. Its memo is kept privately and is not repeated here. What the privacy notice says is for a lawyer and the owner to write; this document gives them a numbered list of facts to hold the notice against ([section 11](#11-the-sentence-and-the-privacy-notice)), and a list of questions ([section 15](#15-for-the-owner-and-for-the-lawyer)). Those questions have since been through a legal review of their own. Its memo is kept privately as well. Where a rule changed after it, this document says what the rule now is, and nothing of the review's reasons.

It is a specification for a browser that has no updater, no blocker, no settings and no host to ask. Nothing in it has been built or tried. Where a number or a wording is a judgement and not a finding, the text says so, and [section 17](#17-assumptions-and-limits) collects those places.

## In brief

| Question | Answer |
| --- | --- |
| Which requests does the browser make on its own? | Three, and no others: for a small signed file that says what is newest (the index), for the blocker's lists, and for a newer version of the browser. All three go to one host of the makers ([section 3.2](#32-the-three-own-requests), [UR1, UR3](#4-the-rules-about-the-list)). |
| What does such a request contain? | The address of the file and three header fields: no identifier, no cookie, no language, no date, no name of the application, and not the version that is running ([section 5](#5-what-a-request-contains); changed after the legal review: there were four fields, one of them `User-Agent`). The requests for the index and for the lists are the same from every copy of the browser on every day. The browser compares versions on the computer, so the check tells the host nothing about the copy that asks; only the download of a newer version shows which kind of computer it is for ([UC1, UC5](#52-the-rules)). |
| How often? | While a check is on (changed after the legal review: these words are new, since both checks may now be off from the start), about once a day while the browser runs, at a moment drawn at random and never at the moment the browser starts: not within 24 hours of a check that worked, and at most four tries of its own in 24 hours when checks fail ([section 7](#7-when)). |
| What can the host still learn? | The internet (IP) address a request comes from, and the time: no request can avoid that. From a download of a newer version, also the kind of computer. The makers can count requests. [Section 8](#8-what-others-can-still-learn-and-how-that-is-limited) says who else sees what, and what limits it. |
| Is it on by default, and does the protection mode matter? | The mode changes nothing here. Whether a check is on in a new profile is set for each release, for each check by itself. Until a qualified lawyer has answered question 1 of [section 15](#15-for-the-owner-and-for-the-lawyer) in writing, a release goes out with both checks off, and the welcome page asks about both, with neither chosen (changed after the legal review: this row used to say that both checks are on in a new profile). Each has a switch in Settings, and with both off the browser contacts its makers' host only when the person presses "Check now" ([section 9](#9-on-off-and-the-two-modes)). |
| How does a test show that a request carries no identifier? | Each request is a constant, so a test can compare it byte for byte with this document ([UT1](#121-ut1-the-three-requests-byte-for-byte)). A second test watches two copies on different days from outside and finds the same bytes ([UT2](#122-ut2-two-copies-two-days-one-constant)). A third runs the browser against a host that offers every means of marking a copy, and finds none taken up ([UT3](#123-ut3-a-host-that-tries)). |
| Is "sends nothing about you to its makers" true? | Of what a request holds: yes, if the browser is built to these rules. The host also sees the address the request arrives from, which the sentence does not mention. The row of the first-run screen's comparison that says "Nothing" is sent to the makers goes further, and is not true as worded once a check exists. In a build in which a check is on by default, the short notice on step 1 has to say that the checks exist and that the host sees the address (UN4). In any build that makes own requests, a view other than the first-run screen does not show the sentence alone (UN5). (Changed after the legal review: the first was a recommendation and the second is new; both are rules of [section 11.2](#112-the-rules).) The two settings say it where they are. This document also proposed two more words for the row, which it has had since #218 ([section 11.3](#113-the-sentence-on-the-screen)). |
| What do the programs in the repository do today? | The window and the headless program make no request of their own. The engine's own window, which is in the Windows test download, loads its project's website when it is started with no address ([section 3.4](#34-what-the-programs-in-the-repository-do-today)). |
| What is for the owner? | Six notes and seven questions for the lawyer in [section 15](#15-for-the-owner-and-for-the-lawyer). The largest: there is no host yet, and until there is one no own request can be shipped at all. (Changed after the legal review: six of the questions now have an answer that the specification can be built against, and question 1, on whether a check may be on before the person has been asked, is left to a qualified lawyer.) |

## Changed after the legal review

The team's legal counsel has been through the seven questions of [section 15](#15-for-the-owner-and-for-the-lawyer) (#176). Its memo is kept privately and is not in this repository. Issue [#233](https://github.com/Preckster/project-sisu/issues/233) lists ten changes that follow from the legal review of #176's questions; two of them are decisions of the orchestrator, which the issue records. The table says what the specification now says for each, and where. None of it is legal text, and no reason of law is given: the short notice and the full notice stay with those who write them.

| # | Issue #233 names | What the specification now says | Where |
| --- | --- | --- | --- |
| 1 | Defaults: UO2, UO7, fact N10 and the section 14 table | Each switch's default is set per release, each on its own. Until a qualified lawyer's written answer to question 1 exists, a release goes out with both checks off and the question of UO7 on the welcome page. This is a decision of the orchestrator; it takes the place of "both on" until that answer exists. A default is read once, when a profile is made | [UO2, UO7](#91-the-rules), [section 9.3](#93-releases-worked), rows 19 and 20 of [section 7.2](#72-worked-days), N10 in [section 11.1](#111-the-facts), [section 14](#14-settings-this-specification-needs), [UT5](#125-ut5-off-is-off) and [UT9](#129-ut9-release-checks) |
| 2 | Section 11.2, in place of point 1 of 11.3 | A build with either check on by default ships only with a short notice on step 1 that states facts N1, N5, N9 and N10, "about once a day" from N2, and a clause for N3. A build with both off says it on the welcome page instead | [UN4](#112-the-rules), point 1 of [section 11.3](#113-the-sentence-on-the-screen), point 7 of [section 11.4](#114-how-the-comparison-is-made) |
| 3 | UL1 and UL2 | What the host may do with a request was recommended, and is now a rule. An address is used only to send the answer and is written to no log; the host keeps totals for each day and each file; requests are counted, never addresses, in any form; no address is looked up to find where it is; a fault log is without addresses; and how long the totals are kept is written down and stated | [UL1, UL2](#82-the-rules), [section 8.3](#83-what-the-host-keeps-worked), N6 and N8 in [section 11.1](#111-the-facts) |
| 4 | UO7 | The conditions that the question keeps to (point 4 of the issue): the question is shown before anything is sent, nothing is chosen for the person, no is as easy as yes, the choice can be changed later in Settings, and the date on which a switch was turned on is recorded, kept in the profile and sent to nobody | [UO7](#91-the-rules), [section 9.4](#94-the-question-on-the-welcome-page-worked), [section 10.4](#104-the-question-on-the-welcome-page), [section 14](#14-settings-this-specification-needs) |
| 5 | UO7, its wording | One default may change without the other | [UO2, UO7](#91-the-rules), rows 7 to 12 of [section 9.3](#93-releases-worked) |
| 6 | UC2 | An own request has no `User-Agent` field, and so does not hold the application's name. It has three header fields, and no header that neither the message nor the file needs. This is a decision of the orchestrator | [UC2](#52-the-rules), [section 5.1](#51-the-three-requests-byte-for-byte), the table of [section 5.3](#53-what-is-never-in-a-request), [section 13](#13-what-this-needs-from-the-engine-and-the-window) |
| 7 | Section 11.4, point 5 | The lawyer's written answer to question 1 is kept with the comparison | Point 5 of [section 11.4](#114-how-the-comparison-is-made) |
| 8 | Section 15 | The table of questions has a column for the status of each: question 1 is for a qualified lawyer, questions 2 to 7 are answered, and for question 6 the hosting agreement goes to a qualified lawyer when a hosting company is chosen | [Section 15](#15-for-the-owner-and-for-the-lawyer) |
| 9 | UT10 | The host's list gains the agreement with a hosting company, the rule of UL1 in it, and a note on the host's certificate | [UT10](#1210-ut10-the-host) |
| 10 | `docs/design/first-run.md`, rule FN1; the welcome page (#78) | The short notice takes about nine lines. The sentence about the makers is not used alone, and the welcome page is where the question of UO7 stands | [Rule FN1 of the first-run screen](first-run.md#52-the-rules) and [its rules FH6 and FH7](first-run.md#9-from-the-screen-to-the-welcome-page); [UN5](#112-the-rules) and [UO7](#91-the-rules) here; [follow-up 19](#16-proposed-follow-ups) |

Other places said what these rules used to say, and were changed with them: rows of "In brief" and of the table of section 1, the table of [section 5.4](#54-beside-the-others), UW5, the paragraphs under the tables of sections 7.2 and 8.1 and the row "The host" of the second, UO5, UO6 and UO8, [UN3](#112-the-rules), [section 11.3](#113-the-sentence-on-the-screen), the table of [section 13](#13-what-this-needs-from-the-engine-and-the-window), the opening of section 12, the notes of section 15, follow-ups 2, 3 and 14, the judgements of [section 17](#17-assumptions-and-limits), and the model with its README. Each is marked where it stands. The tables that the model prints carry no mark in their rows, and the paragraph under each says what changed; the tables of sections 5.3 and 12.2 changed with UC2, and so did the sentences listed under sources 9 and 14. In the same pull request a few places were brought up to date with #218, which has been closed since. They say "taken up in #218" and carry no mark: the legal review did not change them. Two rows were added to the table of words, and five follow-ups to section 16. What the first-run screen's specification says of the two checks was changed in the same pull request. So was [the specification of settings](ux/settings.md#changed-with-own-requests), which was merged while this change was in review and had both checks on in a new profile. Two documents still describe the welcome page without the question: [section 5.13 of the UX direction](ux-direction.md#513-first-run) and [the page about the window](../shell.md#the-new-tab-page-and-the-welcome-page), which describes the page as it is built today, in a build that makes no own request. Neither was changed; [follow-ups 19 and 21](#16-proposed-follow-ups) name them.

## 1. What issue #176 asks for, and where it is

| Issue #176 and its ticket ask for | Where |
| --- | --- |
| Every request the browser makes on its own is listed, with what it contains | [Section 3.2](#32-the-three-own-requests) for the list; [section 5.1](#51-the-three-requests-byte-for-byte) for the bytes. What the engine and the programs in the repository do today is in [sections 3.4 to 3.7](#34-what-the-programs-in-the-repository-do-today) |
| What is requested, how often, from where, with what headers | [Sections 3.2](#32-the-three-own-requests), [5](#5-what-a-request-contains), [6](#6-what-is-fetched-and-when-it-is-used) and [7](#7-when); the host in [UR3](#4-the-rules-about-the-list) |
| No identifiers, no cookies, no stable client ID; no detail in the user agent beyond the version, if that is needed | [UC1 to UC4](#52-the-rules) and the table of [section 5.3](#53-what-is-never-in-a-request). The version is not needed, and is not sent. No `User-Agent` field is sent at all (UC2; changed after the legal review) |
| What the server can and cannot learn (IP address, timing), and how that is limited | [Section 8](#8-what-others-can-still-learn-and-how-that-is-limited) |
| Whether each check is on by default in each protection mode, and how it is switched off | [Section 9](#9-on-off-and-the-two-modes) |
| A test can show a check carries no identifier | [Section 12](#12-tests): UT1 to UT3, and UT5 for "off" |
| The privacy notice draft can be checked against it, line by line | [Section 11.1](#111-the-facts) gives fifteen numbered facts, each with its rules and its test; [section 11.4](#114-how-the-comparison-is-made) says how the comparison is made |
| How the text "sends nothing about you to its makers" is checked against it | [Section 11.3](#113-the-sentence-on-the-screen) |
| That the EU's rule on reading from or storing on a person's device is respected | Not answered here: that is a question of law, and question 1 of [section 15](#15-for-the-owner-and-for-the-lawyer) puts it to the lawyer. What the browser reads from the computer for a request is in [UC1 and UC3](#52-the-rules), and what it stores because of a check is in [section 14](#14-settings-this-specification-needs) |
| A model or script that prints the request list | [own-requests/model](own-requests/model/README.md) |

The specification of the first-run screen handed three things to this document. Its rule FX5 and the last row of its section 5.4 ask that the sentence on the screen be compared with this specification: that is [section 11.3](#113-the-sentence-on-the-screen). Its section 7.2 asks that both checks be the same in both modes: that is [UO2](#91-the-rules). The specification of the site button asks, in its section 6.2 and its follow-up 3, for a plain statement in settings of what bringing the lists up to date sends, and when: that is [UO3](#91-the-rules) and [section 10](#10-what-the-person-sees).

## 2. Words used here

| Word | Meaning |
| --- | --- |
| Own request | A request whose address was chosen by the browser or its makers: neither a page nor the person named it. Short for "a request the browser makes on its own". |
| The makers | Whoever builds and publishes the browser, as in [the first-run screen](first-run.md#2-words-used-here). |
| The host | The one computer name that every own request goes to ([UR3](#4-the-rules-about-the-list)). It does not exist yet. In this document it is `updates.example.org`, which is made up. |
| The index | One small signed file on the host that says which version of the browser and which lists file are the newest ([UV1](#62-the-rules)). |
| The lists file | One file that holds all the lists the blocker reads. |
| The package | The file that holds a version of the browser for one kind of computer. |
| A check | Fetching the index, and then the lists file or the package if the index names a newer one ([UW1](#71-the-rules)). |
| The door | The one piece of code through which every own request leaves the browser ([UR2](#4-the-rules-about-the-list)). |
| A copy | One installed browser with one profile. Two people on one computer have two copies in this sense. |
| Identifier | Any value in a request, or carried by its connection, by which two requests of one copy could be told to belong together, or one copy told from another. |
| The mode | One of the two protection modes of [the first-run screen](first-run.md#7-what-each-mode-sets). |
| The record | What the first-run screen writes into the profile ([its rule FR9](first-run.md#31-the-rules)). |
| The written answer | A qualified lawyer's answer, in writing, to question 1 of [section 15](#15-for-the-owner-and-for-the-lawyer): whether a check may be on before the person has been asked. It is given for each of the two checks by itself ([UO2](#91-the-rules)). There is none yet. (Changed after the legal review: a new row.) |
| The question | What the welcome page of #78 shows for a check that is off by default: its switch, as it stands in Settings ([UO7](#91-the-rules)). (Changed after the legal review: a new row.) |

## 3. Every request, listed

### 3.1 Four kinds of request

A browser's requests differ in who chose the address. This document is about the first kind. It lists the others so that nothing falls between them.

| Kind | Who chose the address | Examples | Where it is specified |
| --- | --- | --- | --- |
| Own requests | The browser or its makers | A check for a newer version; the blocker's lists | Here: sections 3.2 and 4 to 9 |
| Requests the person asks for | The person, by typing, clicking or answering a question | A page; a search; a crash report after a yes | Elsewhere; [section 3.3](#33-requests-the-person-asks-for) lists those that go to the makers or to the search engine |
| Requests the engine adds for a page | The page, or the address of the page | A site's icon; a file the page will need | [Section 3.5](#35-requests-the-engine-adds-while-it-loads-a-page) |
| Requests the system makes for the browser | The system's settings, or a certificate | Looking up a host's name; checking a certificate | [Section 3.6](#36-requests-the-system-makes-for-the-browser) |

### 3.2 The three own requests

| # | Name | What is fetched | Address | When | Made only with |
| --- | --- | --- | --- | --- | --- |
| O1 | The index | One small signed file that says which version of the browser and which lists file are the newest. It is the same file for everybody | `https://updates.example.org/v1/index` | About once a day while the browser runs, at a moment drawn at random: not within 24 hours of a check that worked, and at most four tries of its own in 24 hours (UW2 to UW5); and when the person presses "Check now" | either switch on, or "Check now" |
| O2 | The lists file | One file that holds all the blocker's lists, built by the makers | `https://updates.example.org/v1/lists/{SHA-256 of the file}` | Straight after the index, if the index names a lists file other than the one the browser holds | `blocking.update_lists` on |
| O3 | The package | The newer version of the browser, for this kind of computer | `https://updates.example.org/v1/packages/{name of the file}` | Straight after the index, if the index names a version newer than the one that is running | `updates.automatic` on, or "Check now" |

The host name and the addresses are made up; their form is a proposal. O1 to O3 are the names of the three requests in this document. The table was printed by a small model of the rules, which is in [own-requests/model](own-requests/model/README.md) with its output; so were the other tables and drawings that say so below. (Changed with the blocker's lists, #222.) The row of O2 says when the lists file is fetched as far as this document goes. [Rule BC10 and section 7.4 of the blocker's lists](blocker-lists.md#74-before-a-file-is-fetched) add three cases in which a lists file that the index names is not fetched: the index names it as larger than a lists file may be; the index names it as older than the lists in use; or it is a file that arrived once as the index names it and that this version could not use.

### 3.3 Requests the person asks for

A person sets each of these off. They are listed because they go to the makers or to the search engine, and a reader of the privacy notice will ask about them. "Check now" is the odd one out: its address is the makers' choice, so it is one of the three requests and keeps every rule of section 5; it stands here because a person asks for it.

| Request | To | Set off by | Specified in |
| --- | --- | --- | --- |
| "Check now" | The host | The button in Settings, under About. It is request O1 and what follows it, with not a byte changed ([UW6](#71-the-rules)) | Here |
| A crash report | The makers | A yes to the question after a crash, each time | #177, and [section 5.12 of the UX direction](ux-direction.md#512-updates-and-attention) |
| A report that a site does not work | The makers, or wherever #77 decides | The second step of "Site not working?" in the site button's panel | [Section 5.6 of the UX direction](ux-direction.md#56-how-protection-is-shown) and #77 |
| A search | Brave Search, or the engine chosen | Enter in the address field | [The address field](ux/address-field.md#55-what-a-search-sends), section 5.5 |
| Suggestions while typing | The engine chosen | Each change of the text, once the person has turned suggestions on | [The address field](ux/address-field.md#6-the-switch-for-suggestions-from-the-search-engine), section 6 |

### 3.4 What the programs in the repository do today

The code was read on `dev` at commit `5c55487e4e`, on 11 December 2026. Every file and item named in sections 3.4 to 3.7 and 13 was looked up again at `0cea1c991d` on the same day, the searches listed under the table were repeated there, and the start of `servoshell` was traced there. It was read, not run. "None found" means that a search of `components/`, `ports/` and `preck/` found nothing that makes such a request; the searches are listed under the table.

| Program | Requests of its own today | Where it was read |
| --- | --- | --- |
| The window (`preck-shell`) | None. Started with no address, it opens `about:blank`. Its package has no HTTP client of its own | `preck/shell/src/app.rs`; [docs/shell.md](../shell.md#what-the-window-respects-for-what-comes-next), "The interface sends nothing" |
| The headless program (`preck-headless`) | None to another computer. It talks to the engine that it started, over `127.0.0.1`, and starts that engine on `about:blank` | `preck/headless/src/shell.rs` and `http.rs`; [docs/headless.md](../headless.md) |
| The engine's own window (`servoshell`), which the headless program runs and which is in [the Windows test download](../shell.md#download-a-windows-build) | **One.** Started with no address, it loads the website of the engine's project, `https://www.servo.org`. Nobody asked for that page. Words typed into its address field go to `duckduckgo.com`, which is a request the person asks for | The `fallback` of the argument `URL` in `CmdArgs`, which `parse_arguments_helper` hands on as an address that was given, both in `ports/servoshell/prefs.rs`; `get_default_url` in `ports/servoshell/parser.rs`, called by `App::new` in `ports/servoshell/desktop/app.rs`; `searchpage` in `prefs.rs` |
| The engine | None found: no check for updates, no telemetry, no sending of crash reports, no fetching of lists. The list of sites that are only reached with encryption and the list of public suffixes are files in the build | `Resource::HstsPreloadList` and `Resource::DomainList` in `components/shared/embedder/resources.rs`; `components/net/hsts.rs` |

Searched for: sockets and HTTP clients outside the engine's loading of pages (`TcpStream`, `UdpSocket`, `reqwest`, `ureq`); requests built outside the code that runs pages (`RequestBuilder::new`); addresses written into the code (`"https://`); and words for a check for updates (`updater`, `auto_update`, `check_for_update`), for telemetry and the sending of crashes (`telemetry`, `sentry`, `minidump`), for lists of dangerous sites (`safebrowsing`) and for a test of the network (`captive`). Two hits were something else: a comment in `components/net/decoder.rs` names `reqwest` as the origin of some code, and `check_for_update` in `components/script/dom/visualviewport.rs` is about the size of the view. The blocking library that the roadmap names is not in the tree: `Cargo.lock` does not mention it.

The row for `servoshell` is a finding. The headless program always gives it `about:blank`, so the page is not loaded there. A person who starts `servoshell.exe` from the test download by hand does load it. The address does not come from the setting `homepage`, whose value is `https://servo.org`. On a desktop the command line puts `https://www.servo.org` in the place of an address that was not given, so `get_default_url` is always handed an address, and it falls back on `homepage` only when what it is handed cannot be made into one. The code for Android and OpenHarmony, in `ports/servoshell/egl/app.rs`, falls back on `homepage` when it is given no address or one it cannot read. Changing `homepage` alone would therefore not change what a start with no address loads on Windows. [UR7](#4-the-rules-about-the-list) is the rule, and [follow-up 8](#16-proposed-follow-ups) the work.

### 3.5 Requests the engine adds while it loads a page

A page that the person asked for causes requests that neither the person nor a script of the page asked for at that moment. They go to hosts that the page or its address names, and never to the makers. They are listed because "every request" should mean every request, and because the blocker has to be asked about each of them ([follow-up 7](#16-proposed-follow-ups)).

| What the engine asks for | Of whom | Where it was read |
| --- | --- | --- |
| `/favicon.ico`, when a page names no icon of its own | The site of the page | `maybe_fetch_fallback_favicon` in `components/script/dom/document/favicon.rs` |
| Files that a page will need, found by reading ahead in the page | The hosts the page names | `components/script/dom/servoparser/prefetch.rs` |
| What a page marks as `prefetch`, `preload` or `modulepreload` | The hosts the page names | `fetch_and_process_prefetch_link`, `handle_preload_url` and `fetch_and_process_modulepreload` in `components/script/dom/html/document_metadata/htmllinkelement.rs`. The words `preconnect` and `dns-prefetch` are recognised (`components/script/dom/html/links/relations.rs`); nothing that acts on them was found |
| A question to another site before a script's request to it (a "preflight") | The host the script is about to ask | `cors_preflight_fetch` in `components/net/http_loader.rs` |
| A report that a page broke the security policy it set for itself | The address the page's policy names | `post_csp_violation_to_report_uri` in `components/script/dom/security/cspviolationreporttask.rs`; `send_reports_to_endpoints` in `components/script/dom/reporting/reportingendpoint.rs` |
| A fresh copy of a file it has kept, fetched in the background | The site the file came from | The handling of `stale-while-revalidate` in `components/net/http_cache.rs` |
| The computer's public address, for a call between two browsers | The server the page names in `iceServers` | `components/script/dom/webrtc/rtcpeerconnection.rs`, and `configure` in `components/media/webrtc/`. No server that the engine would use by itself was found |
| What a service worker of a site would fetch between visits | The site | Not made today: `dom_serviceworker_enabled` is off in `components/config/prefs.rs` |

### 3.6 Requests the system makes for the browser

| What | Who is asked | When | Where it was read |
| --- | --- | --- | --- |
| The number that belongs to a host's name | The resolver that the system is set to use: often the network provider's | Before a connection to a host | `DirectConnector::new` in `components/net/door.rs` uses the HTTP library's connector as that library provides it. No resolver of the engine's own, and no lookup over HTTPS, was found in `components/net` |
| Whether a site's certificate is still good | On Windows and macOS, the system, which can ask the certificate's issuer. The engine uses one library for this everywhere but on Android; that library hands the check to the system on Windows and macOS, and makes it by itself on Linux. While the connection is not direct, nobody is asked: the engine checks by itself ([rule XP14 of the proxy design](proxy.md#3-rules)) | When a secure connection is made | `verifier_for` and `RUSTLS_PLATFORM_VERIFIER_CACHE` in `components/net/connector.rs`; the setting `network_use_webpki_roots` chooses a list in the build instead |
| The person's position | With the usual value, nobody: the place is one that the person chooses in Settings, from a list of towns inside the program or as coordinates typed in, and no request is made to find it. With the system's service, which the person can choose in Settings and which is off until then (issue #376): on Windows the system's location service (`Windows.Devices.Geolocation`), which Microsoft says sends location information, nearby Wi-Fi networks and routers, mobile masts and the internet address to Microsoft; on Linux GeoClue, which may ask services on the internet that the computer's set-up names. The browser sends nothing itself and looks at no Wi-Fi network | Only when a page asks, the person agrees, and the person has chosen the system's service; the feature is on in the engine, and the window answers for it itself, so the engine's own source of positions is reached only with that choice, on Linux, through the window's delegate | `LocationGate` in `preck/shell/src/engine/location.rs` (the window's answer; with the usual value it asks nobody) and `preck/shell/src/engine/windows_location.rs` (Windows); `components/servo/geoclue.rs` is the engine's own source, reached only as said; the rules are in [the location](location.md) (LO1, LO3, LS1 to LS4, LP1) and the tests are its LT2 (nothing is sent with the usual value) and LT6 (the system's service is asked only after a site is allowed under it) |
| Whether a downloaded file is safe to open (Windows) | Microsoft's reputation service (SmartScreen), asked by Windows and not by the browser | Windows may ask when the person opens the file, from the list of downloads or from a file manager. The request does not go through the proxy that is set in the browser | `zone_text` and `mark_from_internet` in `preck/shell/src/download.rs` (what the browser tells Windows); `preck/shell/src/download_manager.rs` ("Open" and "Show in folder" hand over to the system) |
| A proxy, if one is named in the environment (`http_proxy`, `https_proxy`, `all_proxy`, `no_proxy`) or in the preferences | That proxy, for every request | Always | `components/net/door.rs` |

The library's own description lists, for Windows, "Windows API certificate verification" and, for macOS, the system's `Security.framework`, each with support for revocation, which it describes as "verifying validity via OCSP and CRLs"; for Linux it lists none.[13] Mozilla's help page says of the same kind of check in Firefox: "This may involve communicating with a third-party status provider specified by the certificate".[5] Which requests Windows makes for a given certificate was not observed for this document ([section 17](#17-assumptions-and-limits)).

**The downloaded file** (added with [#1664](https://github.com/preck-dev/project-sisu/issues/1664)). The browser asks nobody about a download ([rule DL11](ux/downloads.md)) and cannot send Windows' question another way. What it gives Windows is the file's stream `Zone.Identifier`: `ZoneId=3` (the file came from the internet) and `HostUrl=` with the site alone, never the path, the file's name or a query; from a private window no `HostUrl` ([rule DL12](ux/downloads.md)). Windows has the file itself. [Microsoft's privacy statement](https://www.microsoft.com/en-us/privacy/privacystatement), read on 25 December 2026, says: "When either Microsoft Defender SmartScreen or Smart App Control checks a file, data about that file is sent to Microsoft, including the file name, a hash of the file’s contents, the download location, and the file’s digital certificates." So leaving the path out of the mark limits what the browser adds, not what Windows knows about the file. This was not observed: nothing was recorded while a downloaded file was opened.

These requests are made for own requests too: the host's name is looked up, and its certificate is checked. [Section 8.1](#81-who-learns-what) says what follows from that.

### 3.7 Where the browser listens

These are not requests, but they are network. Both are off unless someone starts them.

| What | State today | Where it was read |
| --- | --- | --- |
| The server for developer tools | Off: `devtools_server_enabled` is false | `components/config/prefs.rs`; `components/devtools/lib.rs` |
| The server through which a script drives the engine (WebDriver) | Started only when asked for. The headless program starts it on `127.0.0.1`, unless it is told another address | `start_server` in `components/webdriver_server/lib.rs`; [docs/headless.md](../headless.md#control-it-over-webdriver) |

### 3.8 What will add a row later

None of these exists. Each would be an own request, or close to one, and by [UR4](#4-the-rules-about-the-list) each needs its row in section 3.2 before it is built.

| Not yet designed | Why it would be an own request |
| --- | --- |
| An installer that fetches the browser | The installer chooses the address ([rules FI1 and FI5 of the first-run screen](first-run.md#32-the-installer) already say that it fetches nothing before its two steps are finished) |
| Updates of extensions, and a store for them (phase 4 of the roadmap) | The browser would ask a store about each extension a person has, which says a good deal about that person |
| Lists of dangerous sites (phishing protection, not placed in a phase) | Lists fetched from someone, or addresses sent to someone |
| A part for protected video (phase 4) | Fetched from its maker, who is not the makers of this browser |
| Sync (not placed in a phase) | An account and a server |
| An icon or a description for a search engine the person adds | Fetched from the engine's site |

## 4. The rules about the list

**UR1. Three own requests, and no others.** The browser makes the three requests of section 3.2 on its own, and no other: nothing at start, nothing after an update, no page of news, no count, no list of experiments, no check of whether the network works. Mozilla publishes a help page that "explains various reasons why Firefox may make a connection to the Internet and how you can stop it from doing so";[5] its table of contents, counted for this document, has more than twenty entries. This browser's list is three lines long so that it can be read, tested and kept true.

**UR2. One door.** Every own request leaves through one small piece of code. The door is given the kind of request, one of three, and for O2 and O3 the entry of the index that names the file. It is given nothing else that could go into a request: no profile, no settings, no clock, no language, no version. It cannot be given an address or a header field. Code that cannot reach a value cannot send it, and a reader can check the whole of what is sent in one file. The road a request takes, through a proxy or not, is set where it is set for pages (UC7), and is no part of the request. The door does not use the engine's loading of pages, which adds what a page's request needs and an own request must not have ([section 13](#13-what-this-needs-from-the-engine-and-the-window)).

**UR3. One host.** All three requests go to one host name of the makers, which is written in one place in the code. They use `https:` on port 443. No other host is asked: not a second name for downloads, not the hosts of the people who write the lists ([UV7](#62-the-rules)), not a service that counts. An answer that points elsewhere is not followed ([UC6](#52-the-rules)).

**UR4. A new own request is a change to this document first.** A fourth request, a change to one of the three, or a new header field is made here before it is made in code: a row in section 3.2, its bytes in section 5.1, a line in the model, and the facts of section 11.1. The pull request that changes the door changes this document and test UT1 with it. A reviewer who finds a request in the code that is not in section 3.2 has found a bug. Such a change is also a change in what the browser sends, so the privacy notice is looked at again ([UN3](#112-the-rules)).

**UR5. None before the first-run screen is finished, and none from a program that is not the browser.** Until the first-run screen is finished nothing is sent at all ([its rule FR2](first-run.md#31-the-rules)), and the same holds while its step 1 is shown again (its rule FR11). No clock for a check runs during either. The window's self-check and automated tests, which run in a throwaway profile (its rule FR10), make no own request, so that no test ever reaches the makers' host. The tests of section 12 that try the door itself do so in a test build, against a stand-in on the test machine (UT9). The headless program makes none: it is a tool for scripts, it has no updater, and if it should ever need one that is a change under UR4.

**UR6. The interface still sends nothing.** [Principle 4 of the UX direction](ux-direction.md#51-principles) says that opening a window, a tab, the settings or the address field causes no request. Own requests keep to that: a check is set off by a clock ([section 7](#7-when)), and no act in the interface sends anything at the moment it is done. Two acts lead to a check: pressing "Check now", which is a request the person asks for, and turning a switch on, after which the clock runs by the rules of section 7 (UO6). Opening Settings, or its About page, checks nothing. The principle ends with the sentence "Only what the person asks for goes out." Read by itself, that sentence would rule out any check made by a clock, while [section 5.12 of the same document](ux-direction.md#512-updates-and-attention) plans updates that are fetched in the background. This document takes the principle as it is headed, as a rule about the interface, and makes the three own requests the whole of what goes out unasked. That the principle should name them is [follow-up 18](#16-proposed-follow-ups). (It was taken up in #218: the principle now names the three requests, and no longer ends with that sentence.)

**UR7. A program that is given to people starts on a page of its own.** With no address to open, the browser shows a page that is inside it: the welcome page once, and afterwards whatever #78 and the settings decide, but never a page that has to be fetched. Today the window opens `about:blank` and keeps this rule; the engine's own window does not (section 3.4). Nothing that is handed to people as the browser, or beside it, starts by fetching a website.

## 5. What a request contains

### 5.1 The three requests, byte for byte

```text
# O1, the index
GET /v1/index HTTP/1.1
Host: updates.example.org
Accept-Encoding: identity
Connection: close

# O2, the lists file (the address comes from the index)
GET /v1/lists/5f1c0a6f6d1e7a0c8b1d6c0e2f9a4b3c7d8e9f00112233445566778899aabbcc HTTP/1.1
Host: updates.example.org
Accept-Encoding: identity
Connection: close

# O3, the package for windows-x86_64 (the address comes from the index)
GET /v1/packages/browser-1.4.2-windows-x86_64.exe HTTP/1.1
Host: updates.example.org
Accept-Encoding: identity
Connection: close
```

Each line ends with a carriage return and a line feed, and each request ends with an empty line. The lines that begin with `#` are not part of the requests. (Changed after the legal review: each request used to have a fourth field, `User-Agent`, which held the application's name. UC2 says why it is gone.) The long number in O2 and the file name in O3 are made up; the browser takes both from the index ([section 6.1](#61-an-index)).

### 5.2 The rules

**UC1. Each own request is a constant.** O1 is the same sequence of bytes from every copy of the browser, of every version that keeps to this document, on every kind of computer, on every day. O2 and O3 are constants once the index is given: every copy that fetches a given lists file sends the same bytes, and so does every copy that fetches a given package. Nothing in a request is computed from the profile, the settings or the clock. One thing is taken from the computer, in one request: O3 asks for the package that is built for this kind of computer, and so shows which kind that is. It shows nothing else of the computer, and its address names the version that is fetched, which is the same for everybody, and not the version that is running. This is what makes the absence of an identifier something a test can show: a request that is the same for everybody, or for everybody with the same kind of computer, cannot tell one of them from another ([section 12](#12-tests)).

**UC2. `GET`, HTTP/1.1, three header fields and no body.** The fields are `Host`, `Accept-Encoding` and `Connection`, in that order, with the values of section 5.1. No header is sent that neither the message nor the file needs. (Changed after the legal review, by a decision of the orchestrator that issue #233 records: this rule used to have a fourth field, `User-Agent`, which held the application's name and nothing else, and it called sending the name a judgement.) The secure connection offers HTTP/1.1 only. That is a judgement: one small request a day has no need of a newer version of HTTP, and with one fixed version "the same bytes" means what it says.

- **`Host` is needed by the message.** The standard for HTTP/1.1 says: "A client MUST send a Host header field (Section 7.2 of [HTTP]) in all HTTP/1.1 request messages."[14]
- **`Accept-Encoding: identity` is needed by the file.** It asks for the file as it is, and a file is used only if its length and its SHA-256 are those the index names (UV5). Without the field the host may send the file in any coding: "If no Accept-Encoding header field is in the request, any content coding is considered acceptable by the user agent."[9] The library that makes the request would otherwise add its own list of encodings, which can change from one version of the library to the next.
- **`Connection: close` is needed by the message.** It ends the connection after the answer (UC4), and the standard has a client that keeps no connection open say so in every request.[14]
- **There is no `User-Agent`.** Neither the message nor the file needs the application's name, and a field without the name would not be needed by either. The standard for HTTP says that a user agent "SHOULD send a User-Agent header field in each request unless specifically configured not to do so", and that it "SHOULD NOT generate a User-Agent header field containing needlessly fine-grained detail".[9] The door is configured not to send the field. The version that is running was never in it (UC5). A host that refuses a request without the field cannot be used as it is, and the list of [UT10](#1210-ut10-the-host) has a line for that.

**UC3. Nothing from the computer, the profile or the clock.** [Section 5.3](#53-what-is-never-in-a-request) lists what must never be in an own request, with the reason for each. The list is long on purpose: each entry is something that an updater somewhere sends ([section 5.4](#54-beside-the-others)).

**UC4. Nothing is carried from one request to the next.** The door keeps no memory that a host could write to and read back:

- **No cookies.** A `Set-Cookie` in an answer is dropped. The door has no cookie jar, and never sees the jar that pages use.
- **No validators.** An `ETag` or a `Last-Modified` in an answer is dropped, and no request is conditional. The standard warns that "An entity tag can be abused in ways that create privacy risks", since a tag made to be unique "would become a persistent identifier for as long as the user agent retained the original cache entry".[9]
- **No secure connection is taken up again.** Each request makes a new connection with a full greeting: no ticket from an earlier connection, no early data, and no certificate of the browser's own. The standard for TLS 1.3 says: "Clients SHOULD NOT reuse a ticket for multiple connections. Reuse of a ticket allows passive observers to correlate different connections."[10]
- **One request on a connection.** Reusing a connection "provides servers with the ability to link requests that share a connection".[11] The three requests of one check are close enough in time to be linked anyway; the rule keeps the door simple, and keeps today's check apart from tomorrow's.
- **Nothing else is remembered** from an answer: not that the host asked for encryption in future, not another address for the same service, and no name and password.

**UC5. The comparison is made on the computer.** The index is the same file for everybody. It holds the newest version for every kind of computer, and the browser reads from it the entry that concerns it. The request for the index tells the host neither which version is asking nor on which system. No request ever says which version is running. Tor Browser's design of 2018 describes a check of this kind, which downloads a file named `RecommendedTBBVersions` "and searches that version list for the current value for the local preference".[4]

**UC6. Only a plain answer is used.** An answer counts only if its status is 200 and its body is no longer than the kind allows: 64 kB for the index (a judgement), and the length the index names for the other two. Anything else is a failed check: a redirect is not followed, wherever it points; "not modified" should not come, since nothing conditional was asked (UC4), and is a failed check if it does; a request for a name and password is not answered. No header field of an answer changes what the browser does. The door gives up on an answer that takes too long, after a fixed time.

**UC7. The same road as pages.** If the person has set a proxy for the browser, own requests go through it, as page requests do. If the proxy cannot be reached, the check fails; the door never goes round it. A person who sends their browsing through a proxy or a private network so that sites do not see their address must not be given away to the makers' host by a request they did not make. The host's name is looked up in the same way as a site's.

**UC8. A failure is told to nobody.** A check that fails sends nothing because it failed: no report, no count, no second request that says what went wrong. It is tried again later ([UW5](#71-the-rules)), with the same bytes.

**UC9. Whole files only.** O2 and O3 fetch whole files. There is no request for the rest of a broken download, which would say how far the last one got, and no request for the difference between an old file and a new one, which would say which old file the copy holds. A broken download starts again. This costs traffic, and is a judgement for the first release ([follow-up 5](#16-proposed-follow-ups)). (Changed with the updater, #221.) [Rule VD4 of the updater](updater.md#121-the-rules) keeps it for the first release, and its rule VD8 says when it would be looked at again.

### 5.3 What is never in a request

| Never in an own request | Why | The checker finds it |
| --- | --- | --- |
| An identifier of the copy, the profile or the computer | It would tie one day's request to the next, and with it the addresses the person was at | yes |
| A cookie | A cookie is an identifier that the host chooses | yes |
| The version of the browser that is running | The comparison is made on the computer (UC5), so the host has no use for it; with the address it narrows down who is asking | yes |
| The system, its version or the kind of processor | The same; the index holds the entries for every kind of computer. One request has to show the kind of computer, and shows nothing else of it: O3 asks for the package that is built for it (UC1) | yes |
| The language of the system or of the person | It is read from the computer, and the index has no languages | yes |
| A date, a time, or a count of days or of requests | "Days since the last check" and "days since installation" make one copy recognisable from one request to the next | yes |
| The mode, a setting, or anything from the record of the first-run screen | FR9 and FP3 of the first-run screen: neither is reported to anyone | yes |
| Anything about a page, a site or a search | Own requests have nothing to do with browsing | yes |
| A question mark and anything after it | A query string is where a value is most easily added later without anyone noticing | yes |
| A fresh random value | It identifies nobody by itself, but nothing needs it, and a field that holds a random value today can hold a lasting one tomorrow | yes |
| A validator from an earlier answer (`If-None-Match`, `If-Modified-Since`) | The host chose it, so it works as a cookie does | yes |
| A part of a file (`Range`) | It says how far an earlier download got; a broken download starts again (UC9) | yes |
| A name and password, or a token (`Authorization`) | The files are public | yes |
| A body | The three requests only fetch | yes |
| A `User-Agent` field, with the application's name or without it | Neither the message nor the file needs it (UC2) | yes |
| Any other header field | Three fields are enough (UC2); a fourth is where the next value would go | yes |
| A secure connection taken up again from an earlier one | The ticket for taking it up again is chosen by the host and ties two connections together | yes |
| A connection used for more than one request | Requests on one connection are known to come from one copy | yes |
| A certificate of the browser's own | It would name the copy outright | yes |
| Another host, another port, or no encryption | UR3: one host, and nobody on the way can read or change the request | yes |

The third column is the model's own check. For each row it puts the thing into a request and runs the checker that tests UT2 and UT3 use ([section 12.2](#122-ut2-two-copies-two-days-one-constant)); "yes" means that the checker found it.

### 5.4 Beside the others

No browser was run and watched for this document. What other browsers do is taken from their makers' pages and from one study, read on 11 December 2026; several are years old, and [section 17](#17-assumptions-and-limits) gives the dates.

| Question | What others do | Ours |
| --- | --- | --- |
| What does a check for updates say about the copy that asks? | Firefox's documentation says that the address it asks "communicates to the server information about the system and the currently installed version of Firefox"; its example holds the version, the build, the system and the kind of processor, the language, the channel and the version of Windows.[2] The published protocol of Google's updater has a field for "The number of PST8PDT calendar days since the app was first installed", describes a way of counting in which "the client transmits with each request the number of days since the previous time it sent a message", and has a lasting identifier of which it says: "as user IDs can be used to track users across days, Omaha Client only supports them on an opt-in basis".[3] Tor Browser's makers wrote in 2018 that they "have patched the updater to avoid sending OS and Kernel version information as part of its update pings".[4] | The check says nothing. The download of a package shows the kind of computer, and nothing else (UC1, UC3) |
| Where is the version compared? | In Firefox's design and in Google's protocol, on the server, from what the request says: Mozilla's server "uses this information to determine what XML data to send in response",[2] and in Google's protocol "The server responds for each app either that an update is available, or that there is no update available, or that an error was encountered."[3] In the check that Tor Browser's design of 2018 describes, on the computer.[4] | On the computer (UC5) |
| When is the first check of a run? | In Firefox, "An update check is initiated shortly after Firefox launches."[2] uBlock Origin begins its first round of list updates "(105) seconds after uBO (your browser) is started".[7] | Never at the start: 10 to 70 minutes later, or 1 to 5 when a check is long overdue ([UW3, UW4](#71-the-rules)) |
| Can the check for updates be switched off? | Of Firefox, Mozilla writes: "The ability to disable Firefox update checking was removed years ago", adds that "Advanced users and IT administrators can use a policy to disable Firefox update checks", and warns that "Disabling update checking is not recommended and will leave you open to security vulnerabilities that get fixed in newer versions."[5] LibreWolf "does not have auto-update capabilities, and therefore it relies on package managers or users to apply them".[6] | A switch in Settings ([UO1](#91-the-rules)) |
| Are lists updated without being asked, and from where? | In uBlock Origin the option to update lists automatically "is checked by default (recommended)"; a list is updated "using a newer version from its remote location", and "every 5 days by default" where nothing else sets the time.[7] LibreWolf lists among the connections it makes: "uBlock Origin (uBO): To update its blocking lists that protect against ads, trackers, and malicious domains."[6] Brave has a list headed "Services We Proxy Through Brave Servers", of requests that Chromium would make to Google, and says of them that "Google does not receive any information about which client is performing these requests (not even your IP address)."[8] | From the makers' host alone ([UV7](#62-the-rules)). Whether without being asked is set for each release, and until the written answer exists they are not ([UO2](#91-the-rules); changed after the legal review: this cell used to begin "On") |
| Does the maker say which connections the browser makes by itself? | Mozilla has the help page quoted under UR1.[5] LibreWolf's list of frequent questions names the connections it makes and says of them: "Yes, but they aren't in any way privacy invading and they were carefully evaluated."[6] | Section 3, kept true by [UR4](#4-the-rules-about-the-list) and test UT7 |
| Has anyone looked from outside? | A study at Trinity College Dublin in 2020 measured "the connections to backend servers made by six browsers", decrypted them ("To inspect the content of a connection we use mitmdump") and repeated each test with fresh installations to find identifiers. Of Brave it found: "During startup no perisistent identifers are transmitted by Brave." (spelt so in the study).[1] | [Test UT2](#122-ut2-two-copies-two-days-one-constant) is that method, run by the makers on their own browser |

## 6. What is fetched, and when it is used

### 6.1 An index

```text
{
  "format": 1,
  "serial": 412,
  "issued": "2027-03-02",
  "good_until": "2027-03-16",
  "browser": {
    "windows-x86_64": {
      "version": "1.4.2",
      "file": "browser-1.4.2-windows-x86_64.exe",
      "length": 98765432,
      "sha256": "0b9d2e41c3a85f6e7d1c2b3a49586776655443322110ffeeddccbbaa99887766",
      "urgent": false
    },
    "linux-x86_64": {
      "version": "1.4.2",
      "file": "browser-1.4.2-linux-x86_64.tar.gz",
      "length": 91234567,
      "sha256": "a1b2c3d4e5f60718293a4b5c6d7e8f90a1b2c3d4e5f60718293a4b5c6d7e8f90",
      "urgent": false
    }
  },
  "lists": {
    "date": "2027-03-02",
    "length": 4123456,
    "sha256": "5f1c0a6f6d1e7a0c8b1d6c0e2f9a4b3c7d8e9f00112233445566778899aabbcc"
  }
}
```

Every value is made up, and so is the way of writing it down. What an index must hold is rule UV1; how it is written, and how the signature is attached, is for whoever builds the updater ([follow-up 5](#16-proposed-follow-ups)). (Changed with the updater, #221.) [Section 6 of the specification of the updater](updater.md#6-the-index) now says both. The example above shows what an index holds, and not its form.

### 6.2 The rules

**UV1. The index says what is newest, for everybody at once.** It holds: a serial number that goes up by one with each index the makers publish; the day it was made and the last day on which it may be used; for every kind of computer that a package exists for, the newest version, the name of its file, its length and its SHA-256, and whether the version mends a flaw that is being attacked; and for the lists file its date, its length and its SHA-256. It holds nothing that differs from one asker to the next ([UL3](#82-the-rules)). For a version that mends a flaw under attack, the UX direction lets the browser say more than a dot on the menu button; what it says then is for the updater's design.

**UV2. The index is signed, and the signature is checked on the computer.** The browser comes with the key that checks the signature. An index whose signature does not fit is dropped, and the check has failed. The secure connection alone is not enough: it shows that the file came from the host, and not that the makers made it.

**UV3. Never backwards.** The browser keeps the serial number of the last index it used. An index with a lower number is dropped. A version lower than the one that is running is never offered, and a lists file older than the one in use never replaces it. One of the attacks that the framework for secure updating guards against is being tricked "into installing software that is older than that which the client previously knew to be available".[12]

**UV4. A check that keeps failing is noticed.** An index whose last day has passed is dropped, like one that is not signed. An updater must not be answered "with the same, outdated metadata without the client being aware of the problem".[12] When no check has worked for 14 days although a switch is on, Settings says so under About, and so does a line in the menu (the string `about_failed` of [section 10.3](#103-the-words)). Nothing pops up. Tor Browser's design mentions an updater that "complains to the user after 48 hours go by without a successful response from the server";[4] 14 days is a judgement for a browser that many people open only now and then.

**UV5. A file is used only if it is the file the index names.** The lists file and the package are used only when their length and their SHA-256 are those in the index. Otherwise the file is deleted and the check has failed.

**UV6. The lists come with the browser, and one file holds them all.** Every build contains the lists file that was current when it was built. Blocking therefore works before any request has been made, with no network, and with updating switched off ([rule SE6 of the site button](ux/site-button.md#62-what-the-interface-needs-from-the-blocker) covers lists that cannot be loaded at all). O2 only replaces that file with a newer one. There is one lists file for everybody, with every list in it. If people can one day choose among lists, the choice is made on the computer from that one file, so that the request cannot show the choice. (Changed after the legal review of the blocker's lists, #252.) The lists file is a file of its own in the package, beside the program. It is never built into the program, and no compiled copy of the lists is in the package ([rule BJ10 of the blocker's lists](blocker-lists.md#81-the-rules) and [its rule BF6](blocker-lists.md#61-the-rules)).

**UV7. The makers serve the lists themselves.** The makers fetch the lists from the people who write them, on their own machines, build the lists file, and put it on the host. The browser never asks the hosts of the lists' writers. One party then sees the address of a person's computer and not several, and the request is one this document governs. Whether the lists may be passed on in this way depends on their licences, which the roadmap says are still to be checked ([section 15](#15-for-the-owner-and-for-the-lawyer), note 4). (Changed after the legal review of the blocker's lists, #252.) For the six lists of the first lists file they have been: [section 12 of the blocker's lists](blocker-lists.md#12-for-the-owner-and-for-the-legal-counsel) says which questions were put and that they are answered, and [its section 3.5](blocker-lists.md#35-what-a-release-may-hold) what a release may hold.

**UV8. How an update is installed is not specified here.** This document specifies the requests. What happens to a package after it has been fetched and checked, how the key is kept and replaced, and what a copy does that was unpacked from a zip, belong to the design of the updater, which by the roadmap is reviewed as security-critical ([follow-up 5](#16-proposed-follow-ups)). (Changed with the updater, #221.) That design is [the specification of the updater](updater.md). [Section 5.12 of the UX direction](ux-direction.md#512-updates-and-attention) says what the person sees: the update is fetched in the background and put in place at the next start.

### 6.3 Answers, worked

| # | The host answers | Used | Why |
| --- | --- | --- | --- |
| 1 | The index of the example, signed | yes | Signed, not older than the one held, and still good |
| 2 | The same index, with a signature that does not fit | no | The signature does not fit (UV2) |
| 3 | An index with serial number 409, properly signed: an old one, sent again | no | It is older than the index already held (UV3) |
| 4 | A properly signed index whose last day was 1 March 2027 | no | Its last day has passed (UV4) |
| 5 | A redirect (302) to another address | no | The host answered 302; an answer other than 200 is a failed check (UC6) |
| 6 | "Not modified" (304) | no | The host answered 304; an answer other than 200 is a failed check (UC6) |
| 7 | An answer of 2 MB where an index is expected | no | The answer is larger than an index may be (UC6) |
| 8 | A lists file with the length and the SHA-256 that the index names | yes | Length and SHA-256 are those the index names |
| 9 | A lists file of the right length with another SHA-256 | no | Its SHA-256 is not the one the index names (UV5) |
| 10 | A package that is shorter than the index says | no | Its length is not the one the index names (UV5) |

The browser holds index number 411, and the day is 3 March 2027; both are made up. Rows 2 to 7, 9 and 10 are failed checks, and by UC8 none of them causes anything to be sent. (Changed with the blocker's lists, #222.) Row 8 is "used" as far as the two checks of this document go. A lists file with the right length and SHA-256 then goes through the further checks of [section 7 of the blocker's lists](blocker-lists.md#7-what-the-browser-checks-before-it-uses-a-file), and one that fails there is not used either. For the timing of section 7 of this document the check that brought such a file has worked, and this version does not fetch that file a second time ([its rule BC10](blocker-lists.md#71-the-rules)).

## 7. When

### 7.1 The rules

**UW1. One check is at most three requests.** A check fetches the index (O1). If `blocking.update_lists` is on and the index names a lists file other than the one in use, it fetches that file (O2). (Changed with the blocker's lists, #222.) In three cases it does not, although the index names another file: the note under the table of [section 3.2](#32-the-three-own-requests) has them. If `updates.automatic` is on and the index names a version newer than the one that is running, for this kind of computer, it fetches the package (O3). The table of [section 9.2](#92-the-switches-worked) has every case.

**UW2. After a check that worked, none for 24 hours unless the person asks.** The next one is 24 hours later plus a time between nothing and 6 hours, drawn at random. A copy that is not running then does not check; the browser does not wake the computer or itself. The study of 2020 puts the reason in a sentence: logging an address "once a day has much less potential to be revealing than logging one every few minutes".[1] Once a day is also often enough, on this document's judgement: lists that say nothing else are refreshed every 5 days by uBlock Origin,[7] and an update is put in place only when the browser is next started ([section 5.12 of the UX direction](ux-direction.md#512-updates-and-attention)), so that asking every few hours would gain little.

**UW3. Never at the start, and at a moment drawn afresh.** When the browser starts and a check is due, the check is made between 10 and 70 minutes later, at a moment drawn at random. A check at the start would tell the host, day after day, when this person sits down at their computer. The delay is drawn anew every time. A delay that was drawn once and kept would be a habit by which a copy could be known. A check that may be made again a few minutes after a start, because the 24 hours of UW2 end then, waits as well, and is not made in the 10 minutes after that start (row 18 of section 7.2). The same holds when the first-run screen is finished, when the computer wakes, and when a switch is turned on ([UO6](#91-the-rules)). The numbers are judgements.

**UW4. Long overdue: sooner, but still not at the start.** A copy that has not managed a check for more than 72 hours makes one between 1 and 5 minutes after the start. Without this rule a person who opens the browser for a few minutes at a time would never learn of an update. As in UW3, the same holds when the computer wakes and when a switch is turned on. A copy that has never managed a check is treated in two ways. After a start, whichever start it is, and after the first-run screen is finished, its check waits the 10 to 70 minutes of UW3 (rows 2 and 14 of section 7.2): a start before the first check that worked is treated like a start on a day when a check is due, and never as long overdue. When the computer wakes or a switch is turned on, such a copy counts as long overdue, and its check comes 1 to 5 minutes later (row 12), also where that is within a few minutes of a start. To that there is one exception: in the run in which the first-run screen was finished, or in which the browser took over the answers given to the installer ([rule FI2 of the first-run screen](first-run.md#32-the-installer)), a waking and a switch are followed by the 10 to 70 minutes of UW3 as well. The host is thus not told to the minute when a copy was first started. This has a price: a copy that has never managed a check, and that is closed each time before the moment drawn for it, as it always is when it is closed within 10 minutes of its start, makes no check by itself until it is left open for longer, the computer wakes or a switch is turned on while it is open, or the person presses "Check now". The numbers are judgements, and so is the treatment of a copy that has never checked.

**UW5. A failed check is tried again, a few times, and one rule says when.** Two waits follow a try that failed. Both are counted from the times of the tries, which are kept in the profile (UW8), and not from anything that ends when the browser is closed.

- **The pause.** After a try that failed, the browser makes no try by itself for one to two hours, drawn at random. If the browser starts, the computer wakes or a switch is turned on in that time, the check comes when both the pause and the wait of UW3 or UW4 have ended (row 15 of section 7.2).
- **The count.** The browser keeps the times of its last four tries. Once there are four, it makes no try by itself until the oldest of them is 24 hours old, and up to an hour more, drawn at random. So no try of its own is ever the fifth within 24 hours. This is the one rule for the fourth failure of a browser that was left open and for the start of one that was closed in between: rows 8 and 13 of section 7.2 end at the same minute.

Closing the browser and starting it again therefore begins no count anew and ends no wait early. However often it is started, the browser makes no try by itself within an hour of one that failed, or before the oldest of its last four tries is 24 hours old. Only the part of a wait that is drawn at random is drawn afresh at a start, as every delay is (UW3); with the same draw, neither the pause nor the count ends sooner in a browser that was started again than in one that was left open. That is said of these two waits. The time of up to 6 hours that UW2 adds to its 24 hours is not such a wait: once the 24 hours are over, a start is followed by a check after the 10 to 70 minutes of UW3 (row 5). A try that failed sets the time of the browser's next try anew, whoever asked for it; so does a failed "Check now", and neither wait brings a try into the 24 hours after a check that worked (UW2, and row 16). With both switches off there is no next try: a "Check now" there is followed by nothing, whether it worked or failed (UO4; changed after the legal review: a new sentence, since both switches off is now where a new profile begins). The browser does not hammer a host that is down. "Check now" is held back by neither wait: a person who asks gets a check. A try that the person asked for is one of the last four like any other.

**UW6. "Check now" is the same request.** The button in Settings, under About, makes a check at once. It is O1 and what follows, with not a byte changed: the host cannot tell a check that was asked for from one that was not. A check that was asked for and worked counts as the day's check. With both switches off the button is still there, and is then the only way a check is ever made; [UO4](#91-the-rules) says what it does then. Only a copy that someone else updates has no such button (UO8).

**UW7. Nothing else sets off a check.** Not opening a window, a tab, Settings or About (UR6); not a change of network; not an update that has just been installed; not a crash.

**UW8. The waits are counted from times kept in the profile.** The browser keeps two things there for this purpose: the time of the last check that worked, and the times of its last four tries, whatever set them off. The time of a try is written down when the try is made and not when it ends, so that a try that was cut short still counts, as one that failed. The fixed part of each wait that follows a check or a try (UW2, UW5) is worked out from those times and the computer's clock, and from nothing that is lost when the browser closes; the part that is drawn at random is drawn anew each time (UW3). A kept time that lies later than the clock, as it does after the clock has been put back, is taken as the present moment, and the present moment is written in its place (row 17 of section 7.2). The browser then waits once as it would after a check or a try made just now, and a later start does not begin that wait anew. The times are for the browser's own use and are sent to nobody (UC3; [section 14](#14-settings-this-specification-needs)).

### 7.2 Worked days

| # | What happens | Last check that worked | Draw | The next request for the index | Why |
| --- | --- | --- | --- | --- | --- |
| 1 | The first-run screen has been open for two hours | never | 0.5 | none | The first-run screen is not finished: no request of any kind (UR5) |
| 2 | The screen is finished on Monday at 09:00; the browser has never checked | never | 0.5 | Mon 09:40 | A check is due: 10 to 70 minutes after the first-run screen is finished, never at that moment itself (UW3) |
| 3 | That check worked, and the browser stays open | Mon 09:40 | 0.25 | Tue 11:10 | 24 hours after a check that worked, plus up to 6 hours drawn at random (UW2) |
| 4 | The browser was closed on Monday evening and is started on Tuesday at 08:00 | Mon 09:40 | 0.5 | Tue 12:40 | Less than 24 hours since the last check that worked: the next is 24 hours after it, plus up to 6 hours (UW2) |
| 5 | It is started on Wednesday at 08:00, and has not checked since Monday | Mon 09:40 | 0.1 | Wed 08:16 | A check is due: 10 to 70 minutes after the start, never at that moment itself (UW3) |
| 6 | It is started on Friday at 18:00 for a few minutes, and has not checked since Monday | Mon 09:40 | 0.5 | Fri 18:03 | No check for more than 72 hours: 1 to 5 minutes after the start (UW4) |
| 7 | The check of Wednesday 08:16 fails: there is no network | Mon 09:40 | 0.5 | Wed 09:46 | A failed check is tried again 1 to 2 hours later (UW5) |
| 8 | The fourth try of that day fails as well, at 13:10, and the browser stays open | Mon 09:40 | 0.5 | Thu 08:46 | The oldest of the last four tries is not yet a day old: the next waits until it is, plus up to an hour (UW5) |
| 9 | Both switches are off, and the browser runs all week | Mon 09:40 | 0.5 | none | Both switches are off: no own request at all (UO4) |
| 10 | The person presses "Check now" on Tuesday at 15:00 | Tue 11:10 | 0.5 | Tue 15:00 | The person asked: the same request, at once (UW6) |
| 11 | The computer wakes on Thursday at 07:00 with the browser open; the last check was on Tuesday | Tue 15:00 | 0.9 | Thu 08:04 | A check is due: 10 to 70 minutes after the computer wakes, never at that moment itself (UW3) |
| 12 | Both switches were off, and no check has ever worked; in a later run than that of the first-run screen the person turns one on, on Saturday at 10:00 | never | 0 | Sat 10:01 | No check has ever worked: 1 to 5 minutes after the switch is turned on (UW4) |
| 13 | The same four tries have failed, and the browser is closed and started again on Wednesday at 16:00 | Mon 09:40 | 0.5 | Thu 08:46 | The oldest of the last four tries is not yet a day old: the next waits until it is, plus up to an hour (UW5) |
| 14 | The screen was finished on Monday at 09:00 and the browser closed five minutes later; it is started again at 14:00, and has never checked | never | 0.5 | Mon 14:40 | No check has ever worked: after a start the check still waits 10 to 70 minutes (UW3, UW4) |
| 15 | The check of Wednesday 08:16 has failed, and the browser is closed and started again at 08:30 | Mon 09:40 | 0.5 | Wed 09:46 | The last try failed: the next is 1 to 2 hours after it, whether or not the browser was started again (UW5) |
| 16 | The last check worked on Tuesday at 11:10; "Check now" is pressed at 15:00 with no network, and fails | Tue 11:10 | 0.25 | Wed 12:40 | Less than 24 hours since the last check that worked: the next is 24 hours after it, plus up to 6 hours (UW2) |
| 17 | The computer's clock has been put back: it shows Monday 12:00, and the kept time of the last check is the Thursday after | Thu 10:00 | 0.5 | Tue 15:00 | The kept time of the last check lies later than the clock, and is taken as the present moment: the next is 24 hours later, plus up to 6 hours (UW8) |
| 18 | The last check worked on Monday at 09:40, and the browser is started on Tuesday at 09:39, a minute before a check may be made again | Mon 09:40 | 0 | Tue 09:49 | The 24 hours since the last check that worked end within the wait after the start: the check waits those 10 to 70 minutes (UW2, UW3) |
| 19 | A release that goes out with both checks off: the screen is finished on Monday at 09:00, and the person turns neither switch on | never | 0.5 | none | Both switches are off: no own request at all (UO4) |
| 20 | In that run the person turns the switch for updates on, on the welcome page, at 09:02 | never | 0.5 | Mon 09:42 | A check is due: 10 to 70 minutes after the switch is turned on, never at that moment itself (UW3) |

The days and times are made up, and so are the draws. In row 4 the browser is not due until Tuesday at 09:40, and the draw adds three hours; if it is closed before 12:40, that run makes no request. Rows 6 and 12 are UW4, and row 14 is what UW4 says of a start in a copy that has never checked: it waits as in UW3. Rows 7, 8, 13 and 15 are UW5. Rows 8 and 13 are the same four failed tries, once with the browser left open and once with it closed and started again, and with the same draw they end at the same minute; so do rows 7 and 15, after one failed try. Row 16 is UW2, which holds after a try that failed. Row 17 is UW8, and row 18 is the sentence of UW3 about a check that may be made again just after a start. A draw is a number from nothing to one: each wait is its shortest length plus that share of what it can add. The four tries of the Wednesday in rows 7, 8, 13 and 15 were made at 08:16, 09:46, 11:20 and 13:10, and in row 16 the profile holds the check of 11:10 and the try of 15:00. (Changed after the legal review: rows 19 and 20 are new.) They are a new profile of a release that goes out with both checks off (UO2): nothing is asked of the host until the person turns a switch on, and the first check then waits 10 to 70 minutes, as it does after any switch in the run of the first-run screen (UW4). In rows 1 to 8, 10, 11 and 13 to 18 a switch is on when the row begins: by default, in a release that has a check on, or because the person turned it on.

Besides these twenty rows the model takes eighteen moments, twelve of them a start and six the end of the first-run screen, with eleven draws each, from nothing to one in steps of a tenth. It fails if any of the 198 cases leads to a check at the moment of a start, to one within 10 minutes of a start that is not long overdue, to a check of a copy that has never checked that is not 10 to 70 minutes after a start or after the first-run screen, to a long overdue one later than 5 minutes after a start, or to a second unasked check within 24 hours of one that worked. It takes a copy that has never checked, in a later run than that of the first-run screen, at the same six times of the week and with the same draws, once as the computer waking and once as a switch turned on, and fails if any of the 132 checks does not come 1 to 5 minutes later. It then closes the browser and starts it again at every minute of the 30 hours after one to four failed tries, with the same eleven draws, once where the last check that worked is two days old, once where it was made an hour before the first failed try and once where no check has ever worked: 237,600 cases, each tried as a start, as the computer waking and as a switch turned on. It fails if, with the same draw, the pause or the count ends sooner than in a browser that was left open; if, with any draw, a try comes within an hour of the failed try or before the oldest of four tries is 24 hours old; if, where no check worked in the day before, or none ever, the next try as a whole comes sooner; and if, where none ever worked, the try does not come when the wait that UW4 names for a start, a waking or a switch, in a later run and in the run of the first-run screen, and the two waits of UW5 have ended. It also leaves the host out of reach for three days, 60 times over, while the browser is started again at one of six intervals from 7 minutes to 25 hours and, in half of those runs, "Check now" is pressed five times; it fails if a try that the browser makes by itself is the fifth within 24 hours, or comes within an hour of one that failed, or if the profile holds more than four tries. (Changed after the legal review: what follows is new.) It also takes a new profile of a release that goes out with both checks off, in both modes, at the same six times of the week, once as the end of the first-run screen, once as a start and once as the computer waking, and fails if any of the 36 cases leads to a check. It fails if a copy with one switch on is timed otherwise than a copy with both, whichever switch it is, and if a "Check now" with both switches off is followed by a check.

## 8. What others can still learn, and how that is limited

### 8.1 Who learns what

A request that says nothing still arrives from somewhere, at some time. This table is the honest remainder.

| Who | Sees | Is not told | Limited by |
| --- | --- | --- | --- |
| The host, and so the makers | The internet (IP) address the request comes from, and with it roughly where that is. The time. That a copy of this browser runs there with at least one switch on, or that its person pressed "Check now" (changed after the legal review: the second half is new). From O2: that the copy's lists were older than the newest, which is true of every copy once for each new lists file. From O3: the kind of computer, and that the copy ran an older version | Which copy it is, or whether it is the one that asked yesterday, unless the address is the same. The version that was running. The mode, the settings, the language. Anything about sites, searches or the person | UC1 to UC5; once a day, at a random moment (UW2, UW3), and at most four tries of its own in 24 hours while checks fail (UW5); what the host may record (UL1); the switches (UO4) |
| A company that runs the host's machines for the makers, if there is one | The same | The same | The same, and what the makers agree with it (UL4) |
| The network on the way: the provider, the owner of a wireless network, a proxy | That this address connects to the makers' host, when, and how much is fetched; so, that this browser is in use there, and whether it has just fetched lists or a new version. Not the content, which is encrypted (and public) | Anything the host does not learn | Once a day (UW2), and at most four tries of its own in 24 hours while checks fail (UW5); a proxy or private network of the person's own choosing (UC7) |
| Whoever answers lookups of names | That this address asked for the host's name, and when | What was fetched | The same |
| The issuer of the host's certificate, where the system asks it (section 3.6) | That someone at this address is checking that certificate | Which browser, or why | Not observed, and not in the browser's hands ([section 17](#17-assumptions-and-limits)) |
| A site the person visits | Nothing from an own request. A site can see what the blocker blocks, and so roughly how new its lists are | | [Section 17](#17-assumptions-and-limits) |

Two things follow that the rules cannot remove. First, a host that kept a record of addresses and times could see, for an address that stays the same, on which days this browser was in use there, and for an address that changes, nothing that joins one day to the next. Second, no request says which version is running, but the shape of a connection differs between versions of the libraries that make it. A host that looked closely could tell roughly which version of the browser is asking. It could not tell one copy of that version from another.

The table and the paragraph above say what a host could learn. What this host may do with it is no longer a recommendation: UL1 and UL2 are rules for whoever sets it up and runs it, and [section 8.3](#83-what-the-host-keeps-worked) works an example. (Changed after the legal review: a new paragraph.)

### 8.2 The rules

**UL1. The host uses an address to send the answer, and keeps totals.** (Changed after the legal review: this rule used to ask only that what the host records be written down for the notice, and it recommended what is now points 1, 2 and 6. Decision 2 of [the orchestrator's comment on #176](https://github.com/Preckster/project-sisu/issues/176#issuecomment-7610684598) had taken up the recommendation; it is now the rule.) The browser cannot enforce what a server keeps, so this is a rule for whoever sets up the host and whoever runs it:

1. **An address is used only to send the answer,** and is written to no log.
2. **Of the requests it answers, the host keeps totals for each day and each file,** and no more: one number for each file on each day. No single request that was answered is recorded, and so no time of one. Point 5 has the one exception, for a request that went wrong.
3. **Requests are counted, never addresses,** in any form (UL2).
4. **No address is looked up** to find where it is.
5. **A fault log is without addresses.** What the host writes down when something goes wrong may name the fault, the file and the time. It holds no address. A fault is a request that the host could not answer as it should: a file that is missing, an answer that broke off, a machine that failed. A request that was answered as it should be is no fault, and is not written there.
6. **Nothing is joined to any other record.**
7. **How long the totals and the fault log are kept is written down and stated,** with who runs the host and who can read what it keeps, before the first own request is shipped, so that the writers of the privacy notice have it as a fact ([fact N6](#111-the-facts)).

A host that cannot be run to these points is not used as it is. Either it is set up differently, or this rule is changed here first, with the owner and a lawyer, and the notice is looked at again (UN3). The list of [UT10](#1210-ut10-the-host) goes through each point on the host itself.

**UL2. The makers can count requests, and count nothing else.** Whoever runs a server sees how many requests it answers. From the number of requests for the index in a day the makers can tell roughly how many copies are in use. That number is not about any one person, and it is not sent by the browser: no request holds a count (UC3). It is still something the makers come to know by way of the checks, so the notice says it ([fact N8](#111-the-facts); changed after the legal review: this was a recommendation, which decision 5 on #176 took up). **What is counted is requests, never addresses.** (Changed after the legal review: this sentence and the two after it are new.) The host does not count how many different addresses asked, in any form, and it does not count by country or by town, since no address is looked up (UL1). Two requests from one address count as two, and the host keeps nothing by which it could say that they came from one copy. Nothing more is built into the requests to be counted: no mode, no version that is running, no country, and [rule FR9 of the first-run screen](first-run.md#31-the-rules) already says that no count of modes exists anywhere.

**UL3. The same answer for everybody.** The host gives every asker the same index, the same lists file and, for a kind of computer, the same package. It does not choose an answer by address, by country or by time of day, and it has nothing else to choose by. A host that gave one person a different index would be offering that person a different browser. The signature (UV2) shows that the makers made an index; it cannot show that everybody got the same one. Making that checkable is for the design of the updater ([follow-up 5](#16-proposed-follow-ups)). (Changed with the updater, #221.) [Its section 8](updater.md#8-the-same-index-for-everybody) says what a copy and a monitor can find, and what neither can.

**UL4. Nobody else is brought in.** The host's answers hold no address of anyone else, and the host runs nothing from a third party that sees the requests: no service that measures visitors, and no network of another company's servers in front of it that the writers of the notice have not been told of. Who runs the machines is part of [fact N6](#111-the-facts).

**A relay is the next step, and not this one.** The address itself can be kept from the makers by sending the request through a party that sees the address and not the request. A standard for it exists: with Oblivious HTTP the receiving server "never sees the Client's IP address", and the relay "never sees plaintext HTTP message content".[11] Brave does something like it for requests that would otherwise go to Google, by passing them through its own servers.[8] Tor Browser's check of 2018 was made over Tor.[4] A relay needs a second party to run it, which the makers do not have. It is [follow-up 12](#16-proposed-follow-ups), and by UR4 it would come here first.

### 8.3 What the host keeps, worked

| # | The address a request comes from | The moment | The file |
| --- | --- | --- | --- |
| 1 | `192.0.2.17` | 2027-03-02 09:41 | `/v1/index` |
| 2 | `192.0.2.17` | 2027-03-02 09:41 | `/v1/lists/5f1c0a6f6d1e7a0c8b1d6c0e2f9a4b3c7d8e9f00112233445566778899aabbcc` |
| 3 | `198.51.100.4` | 2027-03-02 14:05 | `/v1/index` |
| 4 | `198.51.100.4` | 2027-03-02 14:25 | `/v1/index` |
| 5 | `192.0.2.17` | 2027-03-02 16:30 | `/v1/index` |
| 6 | `2001:db8::9` | 2027-03-03 08:12 | `/v1/index` |
| 7 | `2001:db8::9` | 2027-03-03 08:12 | `/v1/packages/browser-1.4.2-windows-x86_64.exe` |

| Day | File | Requests |
| --- | --- | --- |
| 2027-03-02 | `/v1/index` | 4 |
| 2027-03-02 | `/v1/lists/5f1c0a6f6d1e7a0c8b1d6c0e2f9a4b3c7d8e9f00112233445566778899aabbcc` | 1 |
| 2027-03-03 | `/v1/index` | 1 |
| 2027-03-03 | `/v1/packages/browser-1.4.2-windows-x86_64.exe` | 1 |

(Changed after the legal review: a new section.) The first table is what reaches the host in two days, and the second is all that it keeps of it, a fault log apart (UL1). The addresses and the moments are made up. Requests 1 and 5 are two requests for the index from one address on one day, and requests 3 and 4 are two from one address within half an hour. All four are counted, and the host keeps nothing that says any two had anything in common (UL2). The model fails if the totals hold anything but a day, a file and a number, if there is a total that is not for a day and a file of a request that was answered, if the totals do not add up to those requests, or if an address or the time of a request is in them.

## 9. On, off, and the two modes

### 9.1 The rules

**UO1. Two switches.** `updates.automatic` decides whether the browser looks for a newer version of itself and fetches it. `blocking.update_lists` decides whether it brings the blocker's lists up to date. Each can be switched off alone.

**UO2. The same in both modes, and a default that is set for each release.** (Changed after the legal review, by a decision of the orchestrator that issue #233 records: this rule used to say that both switches are on in a copy that was never touched.) The mode changes nothing in this document: not the switches, not their defaults, not the requests, not the timing ([rule FP2 of the first-run screen](first-run.md#73-the-rules), and its section 7.2).

- **Each switch has a default of its own, and each default is one constant of the build.** It is set for a release, for each switch by itself: one may be on while the other is off.
- **Until a qualified lawyer's written answer to question 1 of [section 15](#15-for-the-owner-and-for-the-lawyer) exists, a release that makes own requests goes out with both checks off,** and with the question of UO7 on the welcome page. No such answer exists today, so this is the rule for a release made now.
- **With that answer, the default of each check is chosen on it,** for each of the two checks by itself. A check is on by default only where the answer allows it for that check. A release may keep a check off that it could have on.
- **Both courses are built and tested:** a build in which a check is on by default, and a build that asks ([UT5](#125-ut5-off-is-off)). [Section 9.3](#93-releases-worked) works which release may go out.
- **A default is read once, when a profile is made.** From then on the profile holds the value of each switch, whether its person has touched it or not. A later release turns no switch on in a profile that exists, whatever its defaults are, and changes nothing that its person set: a check that is off stays off until its person turns it on. UN3 says so of a profile that is older than the checks, and [rule FR11 of the first-run screen](first-run.md#31-the-rules) of a changed notice. What a release does whose default for a check has gone from on to off, with a switch that is on only because that was the default, is not specified here ([section 17](#17-assumptions-and-limits)); fact N10 is written for the releases that are, and would be looked at again with that case (UN3).

A profile that was made by a version without these checks has both off whatever the release's defaults are ([UN3](#112-the-rules)). This document would have both checks on wherever that may be done. Its reasons, which are judgements:

- **A browser that is not updated is not safe to keep.** [Finding 4 of the UX direction](ux-direction.md#9-findings-about-the-plan) says so of this browser, and Mozilla says it of Firefox.[5]
- **Lists that are not updated stop working by degrees,** and nothing on the screen shows it.
- **The project gains nothing from the default.** A request holds nothing the makers could use, sell or measure; what their host sees of it is in section 8.1, and what they can count is in UL2. [Principle 7 of the UX direction](ux-direction.md#51-principles) forbids choices made in the project's favour, and this is not one.
- **A person who chose Privacy first gains nothing from an out-of-date browser.** The modes differ in what sites get. What the makers' host sees is the same in both.

A release that goes out with both checks off pays for it. A copy whose person leaves the question of UO7 unanswered learns of no security fix until they press "Check now" or turn the switch on, and nothing reminds them (UO5). Whether a check may be on before the person has been asked is question 1 of [section 15](#15-for-the-owner-and-for-the-lawyer), and it is with a qualified lawyer (changed after the legal review: this paragraph used to say only that it is a question for the lawyer, and that UO7 says what changes if the answer is no).

**UO3. Each switch says what it sends, and to whom.** [Section 5.9 of the UX direction](ux-direction.md#59-settings) asks every setting to say in one sentence what it does, and what leaves the computer and to whom if it is on. `updates.automatic` is in Settings under About, where the version is. `blocking.update_lists` is under Privacy and protection, with blocking; its note is the plain statement that the site button's specification asks for. The words are in [section 10.3](#103-the-words). The label of a switch does not change with its state, and the note under it is shown in both states.

**UO4. Off means no own request.** With both switches off the browser makes no own request, ever: the host is not asked, and its name is not looked up, unless the person presses "Check now". With one off, a check still fetches the index, which serves both, and then only what the other switch allows (section 9.2). With `updates.automatic` off the browser does not read what the index says about versions, so it does not learn of a newer one. "Check now" is a check for a newer version: with `updates.automatic` off it fetches the index and, if there is a newer version, the package, once. It fetches newer lists only if `blocking.update_lists` is on.

**UO5. Off is not nagged about.** A switch that is off shows one line under it that says what follows: that the browser learns of security fixes only when asked, or that the lists are no longer being updated ([section 10](#10-what-the-person-sees)). There is no dot, no reminder at start and no question later. (Changed after the legal review: the question of UO7 and the asking of UN3 come before any of this, once each, and are not what this rule forbids.) It is the person's decision, and [principle 3 of the UX direction](ux-direction.md#51-principles) keeps the browser quiet about it.

**UO6. Turning a switch on sends nothing at that moment.** The first check follows by every rule of section 7.1. They treat a switch that is turned on like a start at that moment, with one difference, which UW4 names: a copy that has never managed a check counts as long overdue after a switch, and not after a start. The check therefore comes as a rule between 10 and 70 minutes later (UW3); between 1 and 5 minutes later when a check is long overdue (UW4, with its exception for the run of the first-run screen); not within 24 hours of a check that worked (UW2); and not before a wait of UW5 has ended. A switch, in Settings or on the welcome page (changed after the legal review: the welcome page is new here), is part of the interface, and the interface sends nothing (UR6).

**UO7. A check that is off by default is asked about on the welcome page.** (Changed after the legal review: this rule used to say what would change if "on" could not stand: the two defaults would become off, and the person be offered both on the welcome page of #78, with neither chosen. Until the written answer exists that is now the course of every release (UO2). The rule holds for each switch by itself, so that one default may change without the other, and it names the conditions that the question keeps to (point 4 of issue #233).) In a new profile the welcome page of #78 shows the switch of each check whose default is off, as that switch stands in Settings: its label, its note, its state and its line for "off" ([section 10.4](#104-the-question-on-the-welcome-page)). This document calls that the question. Where one default is on and the other off, the page shows the one that is off. All of these hold:

1. **It is shown before anything is sent.** The note under each switch says what the check sends, to whom, how often, and what the server sees (UO3), and while its switch is off nothing is fetched for a check unless the person presses "Check now" (UO4). Where the other check is on by default, the index, which serves both, is fetched for that one. Turning a switch on sends nothing at that moment, and the first check follows by UO6: as a rule 10 to 70 minutes later (row 20 of [section 7.2](#72-worked-days)).
2. **Nothing is chosen for the person.** A switch whose default is off is off when the page opens, and is drawn as every switch that is off is drawn.
3. **No is as easy as yes.** Leaving the page needs no answer: it is left as it would be left without the question, and a switch that was not touched stays off. Nothing on the page urges: no "recommended", no second question when the page is left, and no way of drawing "on" that makes it the expected answer. The two checks are two switches, and turning one leaves the other as it was (UO1).
4. **It can be changed later in Settings.** The switches on the welcome page are the switches of Settings, in the same words (UO3). Turning one off again is the same act as turning it on.
5. **The date on which a switch was turned on is recorded.** When the person turns a switch on, on the welcome page or in Settings, the browser writes the date into the profile, for that switch. When the person turns the switch off, the date is taken out again. A date therefore stands there exactly while a switch is on because its person turned it on. A check that is on by default has no date: nobody turned it on.
6. **The date is kept in the profile and sent to nobody.** No request holds a date or a setting (UC3), and the door is not given the profile (UR2). [Section 14](#14-settings-this-specification-needs) lists it.

The question is asked once. The welcome page opens once ([rule FH2 of the first-run screen](first-run.md#9-from-the-screen-to-the-welcome-page)), and a switch that is off is not nagged about afterwards (UO5). It is not asked on the first-run screen, whose step 1 asks nothing else ([its rule FN12](first-run.md#52-the-rules)). Other places of this document follow these conditions: UO2, fact N10, the table of section 14, and the comparison of section 11.3. Until a switch is turned on or "Check now" is pressed the browser sends its makers nothing at all, which is more than the sentence and the row claim. A copy that someone else updates has no switch for updates (UO8), and its question is about the lists alone. The same conditions hold wherever else a person is asked about a check; UN3 has one such case. A person whose browser was started with an address finds the welcome page behind the page they asked for ([rule FH3 of the first-run screen](first-run.md#9-from-the-screen-to-the-welcome-page)), and may close it unseen; [follow-up 23](#16-proposed-follow-ups) names that case. [Section 9.4](#94-the-question-on-the-welcome-page-worked) works the question step by step. Every word of it that is not one of the strings of section 10.3 is #78's to write ([follow-up 19](#16-proposed-follow-ups)).

**UO8. A copy that someone else updates.** A build that is made for a system whose own package manager updates programs has no `updates.automatic`: it never fetches a package, and under About it says "Updates for this copy come from where you installed it." in place of the switch and of "Check now". It keeps `blocking.update_lists`, and fetches the index for that. Which builds those are is for whoever packages the browser. Where the switch for the lists is off by default, the question of UO7 shows that switch alone in such a copy, and until it is turned on the copy makes no own request at all (changed after the legal review: a new sentence).

### 9.2 The switches, worked

| Automatic updates | Updating the lists | Nothing is newer | The lists are newer | The browser is newer | Both are newer |
| --- | --- | --- | --- | --- | --- |
| on | on | O1 | O1, O2 | O1, O3 | O1, O2, O3 |
| on | off | O1 | O1 | O1, O3 | O1, O3 |
| off | on | O1 | O1, O2 | O1 | O1, O2 |
| off | off | no request | no request | no request | no request |
| off, and the person presses "Check now" | on | O1 | O1, O2 | O1, O3 | O1, O2, O3 |
| off, and the person presses "Check now" | off | O1 | O1 | O1, O3 | O1, O3 |
| none: a copy that someone else updates (UO8) | on | O1 | O1, O2 | O1 | O1, O2 |

Each cell is what one check asks for. Rows 5 and 6 are UO4: a check that the person asked for, with the switch for updates off. The table is the same for User-friendly and for Privacy first: the model works all 56 combinations of mode, row and situation, and fails if the two modes differ in one.

### 9.3 Releases, worked

| # | A qualified lawyer's written answer to question 1 | Updates by default | The lists by default | Of the facts of UN4, the short notice on step 1 | The welcome page asks about | May the release go out? |
| --- | --- | --- | --- | --- | --- | --- |
| 1 | There is none yet | off | off | states none of them | both | yes |
| 2 | There is none yet | on | on | states all six | neither | no: the check for updates is on by default, and no qualified lawyer has answered question 1 in writing (UO2); the updating of the lists is on by default, and no qualified lawyer has answered question 1 in writing (UO2) |
| 3 | There is none yet | on | off | states all six | the lists | no: the check for updates is on by default, and no qualified lawyer has answered question 1 in writing (UO2) |
| 4 | Both may be on | on | on | states all six | neither | yes |
| 5 | Both may be on | on | on | states N1, N5, N9 and N10 and "about once a day" (N2) | neither | no: a check is on by default, and the short notice on step 1 does not state N3 (UN4) |
| 6 | Both may be on | on | on | states none of them | neither | no: a check is on by default, and the short notice on step 1 does not state N1, N2, N3, N5, N9, N10 (UN4) |
| 7 | The check for updates may be on, the updating of the lists may not | on | off | states all six | the lists | yes |
| 8 | The check for updates may be on, the updating of the lists may not | on | on | states all six | neither | no: the updating of the lists is on by default, and the written answer does not allow that (UO2) |
| 9 | The check for updates may be on, the updating of the lists may not | on | off | states all six | neither | no: the updating of the lists is off by default, and the welcome page does not ask about it (UO7) |
| 10 | The updating of the lists may be on, the check for updates may not | off | on | states all six | updates | yes |
| 11 | The updating of the lists may be on, the check for updates may not | on | on | states all six | neither | no: the check for updates is on by default, and the written answer does not allow that (UO2) |
| 12 | Both may be on, and the makers keep the lists off | on | off | states all six | the lists | yes |
| 13 | Both may be on, and the makers keep both off | off | off | states none of them | both | yes |
| 14 | Neither may be on | off | off | states none of them | both | yes |
| 15 | Neither may be on | off | off | states none of them | updates | no: the updating of the lists is off by default, and the welcome page does not ask about it (UO7) |
| 16 | Neither may be on | off | on | states all six | updates | no: the updating of the lists is on by default, and the written answer does not allow that (UO2) |
| 17 | Both may be on | on | on | states all six | both | no: the check for updates is on by default, and the welcome page asks about it all the same (UO7); the updating of the lists is on by default, and the welcome page asks about it all the same (UO7) |

(Changed after the legal review: a new section.) Each row is a release: the written answer as it then stands, the two defaults, how many of the six facts of UN4 the short notice on step 1 states, and which checks the welcome page asks about. Row 1 is a release made today: there is no written answer, both checks are off, and the welcome page asks about both. Rows 2 and 3 may not go out (UO2). Rows 4 to 6 are UN4: with a check on by default, the short notice states all six facts, or the release does not go out. In row 5 only the clause for N3 is missing, and that is enough. Rows 7 to 12 show one default without the other, either way round: the answer may differ between the two checks, and the makers may keep a check off that could be on. In rows 9 and 15 the welcome page does not ask about a check that is off by default (UO7), and in row 16 the lists are on by default where the answer does not allow it, with updates off. In row 17 the welcome page asks about two checks that are on by default, and the question is for a check that is off (UO7). What a written answer says is not this document's matter: the table takes "may be on" and "may not" as given, for each check. The model fails if a default differs between the modes, if a default follows anything but the answer for its own check, or if a row comes out otherwise than it stands here.

### 9.4 The question on the welcome page, worked

| # | What the person does | Updates | The lists | The dates kept in the profile | Sent at that moment |
| --- | --- | --- | --- | --- | --- |
| 1 | Finishes the first-run screen; the welcome page opens with the question | off | off | nothing | nothing |
| 2 | Turns the switch for updates on, on the welcome page, on 2 March 2027 | on | off | `updates.automatic` turned on by the person on 2027-03-02 | nothing |
| 3 | Leaves the welcome page | on | off | `updates.automatic` turned on by the person on 2027-03-02 | nothing |
| 4 | Turns the switch for the lists on in Settings, on 9 March | on | on | `updates.automatic` turned on by the person on 2027-03-02; `blocking.update_lists` turned on by the person on 2027-03-09 | nothing |
| 5 | Turns the switch for updates off in Settings, on 20 March | off | on | `blocking.update_lists` turned on by the person on 2027-03-09 | nothing |
| 6 | Turns it on again, on 1 April | on | on | `updates.automatic` turned on by the person on 2027-04-01; `blocking.update_lists` turned on by the person on 2027-03-09 | nothing |

(Changed after the legal review: a new section.) One new profile of a release that goes out with both checks off. The dates are made up. Rows 1 to 3 are the welcome page: the question opens with both switches off, one is turned on, and the page is left. Rows 4 to 6 are Settings, where the same switches stand. Row 5 takes the date of the switch for updates out again, and row 6 writes a new one (condition 5 of UO7). The model works the same steps in both modes. It fails if a switch of the question is on before the person has touched it, if a switch has not the label and the note that it has in Settings, if the page cannot be left without an answer, if leaving it changes a switch or a date, if turning one switch turns the other, if a switch that the person turned on has no date or a switch that is off has one, if turning on a switch that is on writes a new date, if the page drops a switch once it is on, if a later release turns a switch on in a profile that exists or changes one that its person set, if a check that is on by default is asked about or carries a date, if the question of a release with one check on by default does not keep to all of this for the other check, or if a copy that someone else updates is asked about updates. No date can be in a request, because the door is not given the profile (UR2); the model can show no more of that than that its requests are the constants.

## 10. What the person sees

A check shows nothing while it runs, and nothing when it finds nothing. An update that is waiting is shown as [section 5.12 of the UX direction](ux-direction.md#512-updates-and-attention) says: a dot on the menu button after a few days, and a line in the menu. New lists are put to use without a word. The pages below belong to #79, which owns Settings; the drawings show what this document needs on them, and the words are proposals for that ticket.

### 10.1 About

```text
+----------------------------------------------------------------------------+
| About                                                                      |
|   Version 1.4.2                                 Last checked: today, 09:40 |
|   This is the newest version.                                [ Check now ] |
|                                                                            |
|   Check for updates automatically                                   [ on ] |
|     About once a day, this browser asks its makers' server whether         |
|     there is a newer version, and downloads it if there is. The            |
|     question is the same from every copy of this browser and says          |
|     nothing about you. A download shows only which kind of computer        |
|     it is for. The server sees the internet address it comes from,         |
|     as every server does.                                                  |
+----------------------------------------------------------------------------+
```

### 10.2 Privacy and protection

```text
+----------------------------------------------------------------------------+
| Privacy and protection                                                     |
|   ... the protection mode and its settings, and blocking ...               |
|                                                                            |
|   Keep the blocking lists up to date                               [ off ] |
|     About once a day, this browser asks its makers' server for newer       |
|     lists of ads and trackers to block. The request is the same from       |
|     every copy of this browser and says nothing about you. The             |
|     server sees the internet address it comes from, as every server        |
|     does.                                                                  |
|     Lists from 2 March 2027                                                |
|     The lists are not being updated. Ads and trackers that are newer       |
|     than 2 March 2027 may not be blocked.                                  |
+----------------------------------------------------------------------------+
```

The second drawing shows the switch off, with the line that follows from it. The version, the dates and the time are made up.

### 10.3 The words

| Name | Text | Where |
| --- | --- | --- |
| `about_version` | Version {version} | Settings, About: the version that is running |
| `about_newest` | This is the newest version. | About, after a check that found nothing newer |
| `about_waiting` | Version {version} has been downloaded. It is installed when you next start the browser. | About, and the line in the menu, when a package is waiting |
| `about_last` | Last checked: {when} | About, beside the version; {when} is a day and a time, or "never" |
| `about_failed` | Updates could not be checked since {date}. | About, and a line in the menu, after 14 days without a check that worked (UV4) |
| `updates_switch` | Check for updates automatically | About: the switch for `updates.automatic` |
| `updates_note` | About once a day, this browser asks its makers' server whether there is a newer version, and downloads it if there is. The question is the same from every copy of this browser and says nothing about you. A download shows only which kind of computer it is for. The server sees the internet address it comes from, as every server does. | About: under the switch, whatever its state |
| `updates_off` | Automatic checks are off. This browser learns of security fixes only when you press "Check now". | About: under the note, while the switch is off |
| `check_now` | Check now | About: button |
| `packaged_note` | Updates for this copy come from where you installed it. | About, in a build that an outside packager updates (UO8); it takes the place of the switch |
| `lists_switch` | Keep the blocking lists up to date | Settings, Privacy and protection, with blocking: the switch for `blocking.update_lists` |
| `lists_note` | About once a day, this browser asks its makers' server for newer lists of ads and trackers to block. The request is the same from every copy of this browser and says nothing about you. The server sees the internet address it comes from, as every server does. | Privacy and protection: under the switch, whatever its state |
| `lists_date` | Lists from {date} | Privacy and protection: beside the switch; the date of the lists file that is in use |
| `lists_off` | The lists are not being updated. Ads and trackers that are newer than {date} may not be blocked. | Privacy and protection: under the note, while the switch is off |

Fourteen strings. The two notes are the plain statement of what is sent: each says how often, to whom, that the request says nothing about the person, and that the server sees the address it comes from; the note about updates also says what a download shows. Each note is three or four short sentences where the UX direction asks for one, which is a judgement: one sentence that said as much would run to more than forty words. The model fails if a note leaves one of those things out, if a label of a switch names a state, or if a string holds a name or mentions donations. "The internet address" stands for the IP address, on the judgement that fewer people know the abbreviation; #81 can ask.

### 10.4 The question on the welcome page

```text
+----------------------------------------------------------------------------+
| ... the welcome page of #78, and its own words ...                         |
|                                                                            |
|   Check for updates automatically                                  [ off ] |
|     About once a day, this browser asks its makers' server whether         |
|     there is a newer version, and downloads it if there is. The            |
|     question is the same from every copy of this browser and says          |
|     nothing about you. A download shows only which kind of computer        |
|     it is for. The server sees the internet address it comes from,         |
|     as every server does.                                                  |
|     Automatic checks are off. This browser learns of security fixes        |
|     only when you press "Check now".                                       |
|                                                                            |
|   Keep the blocking lists up to date                               [ off ] |
|     About once a day, this browser asks its makers' server for newer       |
|     lists of ads and trackers to block. The request is the same from       |
|     every copy of this browser and says nothing about you. The             |
|     server sees the internet address it comes from, as every server        |
|     does.                                                                  |
|     Lists from 2 March 2027                                                |
|     The lists are not being updated. Ads and trackers that are newer       |
|     than 2 March 2027 may not be blocked.                                  |
|                                                                            |
|   ... a line of #78's that says both are off until they are turned on,     |
|   and where in Settings they are found again ...                           |
+----------------------------------------------------------------------------+
```

(Changed after the legal review: a new section.) The welcome page is #78's, and the two lines between dots stand for what is #78's to word. What this document needs on the page is the two switches as they stand in Settings, each with its note and its line for "off" (UO7). In a release in which one check is on by default, only the other is shown. The drawing adds no string: every word of the two switches is one of the fourteen of section 10.3. The line for "off" under the first switch names a button that is not on this page; a line of #78's says where it is found. The date is made up.

## 11. The sentence, and the privacy notice

### 11.1 The facts

This is not wording. It is what the browser does if it is built to this document, as numbered facts, for the people who write the notice. It takes the place of the last row of [section 5.4 of the first-run screen](first-run.md#54-facts-the-notice-has-to-agree-with), which pointed here.

| # | Fact | Rules | Shown by |
| --- | --- | --- | --- |
| N1 | The browser makes three kinds of request on its own, all to one host of its makers: for the index, for the lists file and for a newer version. It makes no other request that neither a page nor the person asked for | UR1, UR3 | UT1, UT7 |
| N2 | While a check is on, the browser asks for the index about once a day while it is running, at a moment drawn at random and never at the moment it starts. After a check that worked it does not ask again for 24 hours, unless the person presses "Check now". A check that failed is tried again, with at most four tries of its own in 24 hours | UW2, UW3, UW5, UW6 | UT6 |
| N3 | The requests for the index and for the lists file are the same from every copy of the browser. The request for a newer version is the same from every copy on the same kind of computer. None holds an identifier, the version that is running, a language, a date, a setting, or anything else read from the profile | UC1, UC2, UC3 | UT1, UT2 |
| N4 | No cookie is sent or kept. Nothing the host sends is kept, except the files themselves once they have been checked | UC4, UC6, UV2, UV5 | UT3, UT4 |
| N5 | The host sees the internet (IP) address that each request comes from, and the time, as every server does | Section 8.1 | none: it is how the network works |
| N6 | Who runs the host, what it records of a request, and for how long: **to be supplied by the owner when the host is set up**. Rule UL1 says what it may record: no address, and of the requests it answers no more than totals for each day and each file | UL1, UL4 | UT10 |
| N7 | The download of a newer version shows the host which kind of computer it is for, and nothing else about the computer. No request says which version was running | UC1, UC5 | UT2 |
| N8 | From the number of requests, the makers can tell roughly how many copies of the browser are in use. The count says nothing about any one of them. It is a count of requests: addresses are never counted | UL2 | UT10 |
| N9 | Each of the two checks can be switched off in Settings. With both off, the browser contacts its makers' host only when the person presses "Check now" | UO1, UO4, UW6 | UT5 |
| N10 | Whether a check is on in a new profile is set for each release, for each of the two checks by itself, and is the same in both protection modes. A check that is on by default is on from the first start until the person switches it off. A check that is off by default stays off until the person turns it on, on the welcome page or in Settings; "Check now" looks for a newer version whatever the switches say (N9). Until a qualified lawyer has answered question 1 of section 15 in writing, a release goes out with both checks off | UO2, UO7, UN3 | UT5 |
| N11 | A check that fails is reported to nobody | UC8 | UT4 |
| N12 | No request is made before the first-run screen is finished | UR5 | UT5 |
| N13 | The lists come from the makers' host and from nowhere else: the people who write the lists are not contacted | UV7 | UT7 |
| N14 | To reach the host, the computer looks up its name, as it does for any site. Whoever answers such lookups, and the network on the way, can see that this browser is in use there. On Windows and macOS the system may also ask the issuer of the host's certificate whether it is still good | Section 8.1, UC7 | none: not observed (section 17) |
| N15 | The person's position is, with the usual value, a place that the person chooses in Settings, from a list of towns that is inside the program or as coordinates typed in. It is kept on the computer. A site that the person allows is told that place, and nothing else, when it asks; nobody is asked where the person is, and nothing is sent to find it, to the makers or to anyone. With no place chosen, a site that is allowed is told that no position is available. Nothing guesses a place from the internet address, the time zone, the language or nearby networks. The person can instead choose, in Settings, this computer's location service (off until then). Then, only when a site that is allowed under that choice asks, the browser asks the system where the computer is: on Windows, Windows' location service, of which Microsoft says that, while it is on, the computer sends location information, nearby Wi-Fi networks and routers, mobile masts and the internet address to Microsoft, after removing what identifies the person or the computer, that this may be shared with the providers of location services that Microsoft works with, and that, with a Microsoft account, the last known location is saved to the cloud; on Linux, GeoClue, which may ask one or more services on the internet that the computer's set-up names. The browser itself sends nothing, looks at no Wi-Fi network, and tells the site only the point and its accuracy. Allowances that were given under one source are not carried out under the other | Rules LO1, LO3, LO5, LP1, LP3, LP5 and LS1 to LS4 of [the location](location.md) | Test LT2 of [the location](location.md#7-tests): `preck-shell --check-place` and `--check-location`, which the automated checks run under a trace of the program's network calls; for the system's service its test LT6, `preck-shell --check-system-location` (a stand-in for the service, and on Windows one call of the real one) |

"The two checks" are the check for updates and the updating of the lists. N6 is the one fact that nobody can supply yet. N5, N8 and N14 are true of every program that asks a server for anything; they are listed because a person would not think of them, and because the sentence on the screen is read without them in mind. (Changed after the legal review: N10 used to say that both checks are on in a new profile from the first start; N2 now begins "While a check is on"; N6 names the rule that the host keeps to, and N8 says what is counted.)

### 11.2 The rules

**UN1. The notice is compared with the facts line by line.** Before a release, every sentence of the privacy notice, short and full, that says what the browser sends by itself, to whom, how often or what a server sees, is matched with a fact of section 11.1. Section 11.4 says how.

**UN2. A claim on the screen about the makers waits for the tests as well.** [Rule FX5 of the first-run screen](first-run.md#12-every-word-of-the-screen) has the sentence of section 11.3 compared with this document by the owner and the lawyer before release. This rule adds the tests to that comparison, and does not replace it: the sentence, and the like sentence of the welcome page, are shipped only in a build in which tests UT1 to UT5 pass, or in a build that has no door at all, in which there is nothing to test. The row "Sent to the makers of this browser" of the first-run screen's comparison is not shipped in its present words in a build that has a door (section 11.3). (It was taken up in #218: the row now has the words "about you".)

**UN3. When a fact changes, the notice is looked at again.** A change under UR4 changes a fact. [Rule FR11 of the first-run screen](first-run.md#31-the-rules) names a change in what the browser sends, to whom or why, as the kind of change to the notice that matters, for which step 1 is shown again; whether a given version of the notice is such a change is decided by those who write it, as that rule says. The same rule says that a changed notice never turns a sending on by itself, and that whatever the browser is to send that it did not send before is asked about where it happens. A new own request is therefore not switched on, by an update alone, for people who already use the browser. That holds for the three requests of this document as well: if a release goes out without them and a later one brings them, by that rule a profile that exists already has both switches off until its person has been asked, and only a new profile starts with the defaults of that release (UO2; changed after the legal review: this used to read "starts with both on"). The asking keeps to the conditions of UO7, and a switch in such a profile is off until its person turns it on (changed after the legal review: a new sentence). Where and how they are asked is not specified here ([follow-up 2](#16-proposed-follow-ups)). It is a reason to ship the checks with the first release that is meant for people ([section 15](#15-for-the-owner-and-for-the-lawyer), note 1).

**UN4. A build with a check on by default has a short notice that says so.** (Changed after the legal review: a new rule, in place of point 1 of section 11.3, which recommended it.) A build with either check on by default ships only with a short notice on step 1 of the first-run screen that states facts N1, N5, N9 and N10, "about once a day" from N2, and N3 in a clause. In plain words: there are requests of the browser's own, to its makers' server, for updates and for lists (N1); they are made about once a day (N2) and say nothing about the person (N3); the server sees the internet address they come from (N5); each can be switched off, and the notice says where (N9); and the notice says which of the two is on in a new profile (N10). These are facts to be stated. The words are for the writers of the notice: the short notice is a placeholder in this repository until it is written and approved ([rule FN9 of the first-run screen](first-run.md#52-the-rules)), and [its rule FN1](first-run.md#52-the-rules) gives it about nine lines. In a build with both checks off by default the same is said on the welcome page instead, at the question and before a switch can be turned on (UO7): the note under each switch states N1, N2, N3 and N5 for its check; that a check can be switched on and off is plain from its switch (N9); and that both are off until then, and where in Settings they are found again, is said in a line of #78's (N10). Step 1 shown again to a profile that exists changes no switch (UO2). Point 7 of section 11.4 is the check of this rule.

**UN5. The sentence about the makers is not used alone.** (Changed after the legal review: a new rule.) In a build that has a door, a view of the browser that shows the sentence of section 11.3, or one like it, does not show it alone. Either the view itself states facts N1 and N5, that requests of the browser's own go to its makers' server and that the server sees the internet address they come from, or one press in that view opens the full privacy notice. On the welcome page of #78 the notes of the question state both facts for each check that the question shows (UO7). Where a check is on by default, and so is not shown there, the page does one of the two for the sentence; which of them, is #78's. The first-run screen is not this rule's matter: its sentence stands at step 2, and [rule FX5 of that specification](first-run.md#12-every-word-of-the-screen) has it read against this document before release. A build without a door sends its makers nothing, and there the sentence may stand alone (UN2). Where the makers use the sentence outside the browser, on a website or in the notes of a release, is not this document's to rule; [follow-up 22](#16-proposed-follow-ups) asks the same of those places.

### 11.3 The sentence on the screen

Step 2 of the first-run screen says: "Both modes block ads and trackers, and neither sends anything about you to the makers of this browser." Its comparison had the row "Sent to the makers of this browser: Nothing" when this document was written; since #218 the row reads "Sent about you to the makers of this browser", and the table below goes through the earlier words. The welcome page is to say that the browser "sends nothing about the person to its makers".

| Part of the sentence | What the browser does | Fits? |
| --- | --- | --- |
| "neither sends anything about you" | The browser sends three kinds of request to the makers' host, about once a day. None holds anything about the person, the computer or the profile (N3), and nothing is kept that could mark the copy (N4). A request for a package shows the kind of computer (N7) | Yes, for what a request holds, if tests UT1 to UT3 pass. The sentence does not claim that nothing is sent. It claims that nothing that is sent is about the person |
| "to the makers of this browser" | The host is the makers' (N1); who runs its machines is part of N6 | Yes |
| What the sentence leaves out | The host sees the address the request comes from, and the time (N5). The makers can count requests (N8) | The sentence is silent on it |
| The row "Sent to the makers of this browser: Nothing" | Three kinds of request are sent to the makers' host | **Not as worded.** Read by itself, the row says that nothing at all is sent, and that stops being so with the first check. The row leaves out the two words "about you" |

This document's finding, as a matter of what people will understand and not of law: the sentence is true of what a request holds. It is silent about what arrives with any request, and a person who learns later that their browser has contacted its makers every day may feel that the sentence promised more than it kept. The row of the comparison goes further than the sentence, and is not true as worded once a check exists. Four things were recommended, and none is legal wording. The first is now a rule (changed after the legal review):

1. **The short notice on step 1 says that the checks exist and that the host sees the address,** so that the sentence at step 2 is read by someone who has just been told. (Changed after the legal review: this point was a recommendation, and named facts N1, N5 and N9. It is now [rule UN4](#112-the-rules), which also names N10, "about once a day" from N2 and a clause for N3. Rule UN5 says what the sentence needs where it is shown elsewhere.)
2. **The two switches say it where they are** (section 10.3), so that it can be found again.
3. **The row of the comparison gains the words that the sentence has.** The proposal is "Sent about you to the makers of this browser", with "Nothing" under both modes as now. The row's words belong to the first-run screen's specification, so this is [follow-up 1](#16-proposed-follow-ups) and not a change made here. (It was taken up in #218: the row now reads so.)
4. **The usability test (#81) asks** what people take the sentence to mean, and whether a daily check for updates is within it.

Whether the sentence and the row may stand as they are beside a daily request was put to the lawyer as question 3 of [section 15](#15-for-the-owner-and-for-the-lawyer). (Changed after the legal review: the question has its status there, and what follows from the review in this document is UN4 and UN5. The owner and the lawyer still read both before release, as [rule FX5 of the first-run screen](first-run.md#12-every-word-of-the-screen) has it.) In a release that goes out with both checks off, the browser sends its makers nothing until the person turns a switch on or presses "Check now", and until then even the row's earlier words, that nothing is sent, would be true (UO7). The two sentences about quitting on the first-run screen, which both say that nothing is sent, are kept true by UR5.

### 11.4 How the comparison is made

1. Whoever compares takes the notice, short and full, and marks every sentence that says what the browser sends, to whom, how often, what a server sees or records, or how something is switched off.
2. Beside each marked sentence goes the number of the fact it states: N1 to N15 here, and the other rows of [section 5.4 of the first-run screen](first-run.md#54-facts-the-notice-has-to-agree-with) for what is not an own request.
3. A marked sentence with no fact beside it says something that no specification backs. Either the notice is wrong, or the browser does something that is not specified. One of them changes before release.
4. A sentence that says less than its fact, or more, is rewritten by the people who write the notice. It is not rewritten here.
5. For each fact, the test in its last column has passed on a test build made from the code of the release, and UT9 has passed on the release itself. N6 has been filled in by the owner. Where a qualified lawyer has answered question 1 of section 15 in writing, the answer is kept with the comparison (changed after the legal review: this sentence and the next are new). A release in which a check is on by default has such an answer for that check; a release made before there is one has both checks off, and the comparison says so (UO2).
6. The comparison is kept with the release: the sentences, the facts beside them, the two defaults of the release, who compared, and the date. (Changed after the legal review: the two defaults are new in this list; UT9 reads them from here.) Rule FX5 of the first-run screen names who: the owner and the lawyer.
7. (Changed after the legal review: a new point.) In a release that has a door: where either check is on by default, the sentences of the short notice have N1, N5, N9 and N10 beside them, and "about once a day" from N2 and the clause for N3; if one is missing, the release does not go out as it is (UN4). For each check that is off by default, whoever compares opens the welcome page in a new profile and finds its switch there, off, with its note under it (UO7), and on the same page the line of #78's that says that the checks shown are off until they are turned on, and where in Settings they are found again (UN4). For a check that is on by default, they find on that page one of the two things that UN5 asks for.

## 12. Tests

None of these can be run today: there is no door. Until there is, the model stands in for the first three. It holds the three requests and the checker, and section 12.2 shows the checker at work. A second script in the model's folder breaks the model on purpose, once for each of 88 faults, and the model's checks fail each time. (Changed after the legal review: there were 37; the others break the rules that were changed or added then.) Tests UT2, UT3 and UT7 need checks to be made. In a build with both checks off by default, the script turns both switches on in each copy before the clock is moved, and each of the three fails if it has seen no request at all; a browser that asks nothing would pass them otherwise (changed after the legal review: the last two sentences are new).

### 12.1 UT1: the three requests, byte for byte

A unit test of the door: for each of the three kinds, with the index of section 6.1, the bytes it produces are the bytes of section 5.1. A second unit test shows that the door cannot be given anything else: its only inputs are the kind and an entry of an index (UR2). This is the test that fails when someone adds a header field.

### 12.2 UT2: two copies, two days, one constant

The method of [test FT2 of the first-run screen](first-run.md#132-ft2-nothing-written-nothing-sent) and of the study of 2020: the program is watched from outside.[1] A stand-in host on the test machine takes the place of the makers' host and records every byte it receives, and how each connection was made. The browser is run against it as several copies that differ in everything a request could give away: the profile, the language of the system, the mode, the settings, the version, the kind of computer, and the day, with the clock moved. The study flagged as a potential identifier any value that "changes between requests, across restarts and/or across fresh installs";[1] here every recorded request must be equal, byte for byte, to the constant of section 5.1: one constant for the index, one for a given lists file, and for a package one for each kind of computer. If the requests of copies that differ in all of those are the same bytes, then no byte depends on any of them; and the requests for a package must differ between two kinds of computer in the name of the file and in nothing else.

| Copy | Profile | Language of the system | Mode | Version | Computer | Day | Its request for the index, through the door | The same request, dressed as the engine dresses a page's |
| --- | --- | --- | --- | --- | --- | --- | --- | --- |
| A | a new one | en-GB | user-friendly | 1.4.1 | windows-x86_64 | Monday | the constant of section 5.1; no mark | 6 marks: the version of the browser that is running; the system, its version or the kind of processor; the language of the system or of the person; anything about a page, a site or a search; a `User-Agent` field, with the application's name or without it; any other header field |
| B | another new one | sv-SE | privacy-first | 1.4.1 | windows-x86_64 | Monday | the constant of section 5.1; no mark | 6 marks: the version of the browser that is running; the system, its version or the kind of processor; the language of the system or of the person; anything about a page, a site or a search; a `User-Agent` field, with the application's name or without it; any other header field |
| A again | the profile of A | en-GB | user-friendly | 1.4.1 | windows-x86_64 | Tuesday | the constant of section 5.1; no mark | 9 marks: a cookie; the version of the browser that is running; the system, its version or the kind of processor; the language of the system or of the person; anything about a page, a site or a search; a validator from an earlier answer (`If-None-Match`, `If-Modified-Since`); a `User-Agent` field, with the application's name or without it; any other header field; a secure connection taken up again from an earlier one |
| C | a third | de-DE | user-friendly | 1.3.0 | linux-x86_64 | Thursday | the constant of section 5.1; no mark | 6 marks: the version of the browser that is running; the system, its version or the kind of processor; the language of the system or of the person; anything about a page, a site or a search; a `User-Agent` field, with the application's name or without it; any other header field |

The table shows the request for the index. Its eighth column is what the test must find. The ninth shows why it has to be a test: it is the same request as the engine's loading of pages would dress it today, with the field names found in the engine ([section 13](#13-what-this-needs-from-the-engine-and-the-window)) and made-up values. The third row adds what a page's request would bring back from an earlier answer. The checker is the one of section 5.3.

How the test build is pointed at the stand-in host, and that a release cannot be pointed anywhere, is test UT9.

### 12.3 UT3: a host that tries

The stand-in host offers every means a server has of marking a copy. The browser makes two checks against it, a day apart by the clock.

| # | The stand-in host | What the browser must do | What the test looks at |
| --- | --- | --- | --- |
| 1 | ... answers the index with a `Set-Cookie` that holds an identifier | Keep nothing of it | The next request, a day later: no `Cookie` |
| 2 | ... answers with `ETag` and `Last-Modified` | Keep neither | The next request: no `If-None-Match`, no `If-Modified-Since` |
| 3 | ... hands out a ticket for taking the secure connection up again | Not use it | The next connection: a full greeting, with no ticket and no early data in it |
| 4 | ... asks for a certificate from the browser | Send none | The connection: no certificate from the browser |
| 5 | ... answers 401 and asks for a name and password | Treat it as a failed check | No second request with `Authorization`; nothing asked of the person |
| 6 | ... answers 302 to another host | Not follow it | No connection to the other host |
| 7 | ... answers 302 to its own address with a token in it | Not follow it | No request for that address, now or a day later |
| 8 | ... answers with `Strict-Transport-Security`, `Alt-Svc` and `Clear-Site-Data` | Take no notice | The next request: the same host, port and bytes |
| 9 | ... keeps the connection open after the answer | Close it | The next request arrives on a new connection |
| 10 | ... answers very slowly, or without end | Give up after a fixed time and a fixed size | The connection is closed; the check counts as failed; nothing is reported |

After every row the second check's requests must be the constants again, on new connections.

### 12.4 UT4: what is fetched is checked

The rows of [section 6.3](#63-answers-worked) as tests of the code that accepts an index and a file, and then against the stand-in host: an index that is not signed, one that is too old, one past its last day, and a file with the wrong length or the wrong SHA-256 are not used; the browser goes on with what it had; and the host receives nothing because of the failure (UC8).

### 12.5 UT5: off is off

Watched from outside, with the clock moved forward over three days in each run:

| Run | Must be seen |
| --- | --- |
| The first-run screen is left open at step 1, and at step 2 | No connection, and no lookup of the host's name (UR5) |
| Step 1 shown again is left open | The same |
| Both switches off | The same (UO4). Then "Check now" is pressed: O1, and O3 if the host has a newer version; never O2. Nothing follows it by itself, whether it worked or failed (changed after the legal review: a new sentence) |
| A new profile in which no setting was touched, in a build with both checks off by default, as every release is until the written answer exists | No connection, and no lookup of the host's name, in both modes (UO2, UO4). The welcome page shows the question with both switches off (UO7) |
| The same, and the script turns one switch on, on the welcome page | No connection in the 10 minutes after that. Then checks as in section 7.2, with O2 or O3 only as that switch allows. The profile holds a date for that switch and none for the other (UO7) |
| A new profile in which no setting was touched, in a test build with a check on by default | Checks as in section 7.2, in both modes (UO2). The welcome page shows no switch for that check (UO7) |
| A profile made by a build with both checks off, in which no switch was touched, opened by a test build with a check on by default | No connection: a default is read once, when a profile is made (UO2) |
| `updates.automatic` off, with a newer version and newer lists on the host | O1 and O2, and never O3 |
| `blocking.update_lists` off, likewise | O1 and O3, and never O2 |
| The window's self-check, and every automated test that is not one of this section | No connection to the real host or to the stand-in (UR5) |

(Changed after the legal review: the table used to have one row for a new profile in which no setting was touched, which said "Checks as in section 7.2, in both modes". Both checks were then on in every build. Rows 4 to 6 take its place, and row 7 is new.)

### 12.6 UT6: when

The rows of [section 7.2](#72-worked-days) as unit tests of the code that decides when the next check is, each with the draw its row names. Then, for many draws: no check at the moment of a start; none within 10 minutes of a start unless a check is long overdue (UW4); in a copy that has never managed a check, none within 10 minutes of a start unless the computer wakes or a switch is turned on in that time, none within 10 minutes of a waking or a switch in the run of the first-run screen, and, in a later run and where no wait of UW5 is running, one between 1 and 5 minutes after a waking or a switch (UW4); never an unasked check within 24 hours of one that worked; never an unasked try that is the fifth within 24 hours or comes within an hour of one that failed, however often the browser is started; and, with the same draw, never a pause or a count that ends sooner because the browser was closed and started again. The code under test reads its times from a profile that the test wrote, a kept time that lies later than the clock among them, and the test reads the profile afterwards, so that it covers what is kept (UW8).

### 12.7 UT7: the list is complete

Three checks that nothing leaves except through the door:

- **In the code:** the host's name stands in one file; the packages of the window depend on no HTTP client but the one the door uses; the door knows three kinds. The automated checks fail a pull request that changes any of these without changing section 3.2.
- **From outside, idle:** the browser is started, the first-run screen is finished, and it is left on its own page for 24 hours by the clock, as in one of the tests of the study of 2020.[1] Every connection goes to the stand-in host, and each is one of the three.
- **From outside, in use:** the same while a script loads test pages from a local server. Every connection goes to the stand-in host or to the local server.

### 12.8 UT8: programs that are handed out

Every program in a download that is meant for people is started with no address and a new profile, watched for 15 minutes, and closed. No connection is made: the browser shows its first-run screen and sends nothing (UR5), and no other program has a reason to connect (UR7). Today the engine's own window would fail this test (section 3.4).

### 12.9 UT9: release checks

Of a release build only: the host's name is not `example.org` or any other stand-in; the key that checks the index is the makers' and not a test key; and no option, setting or environment variable can point the door at another host or make it accept another key. The stand-in host of UT2 and UT3 is reachable only from a test build. The two constants that hold the defaults are those written down for this release with the comparison of section 11.4, and while no written answer to question 1 is kept there, both are off (UO2; changed after the legal review: a new sentence).

### 12.10 UT10: the host

Not a program, but a list for whoever sets up the host, gone through before the first release and after every change to the host: it sets no cookie; it redirects nowhere; it gives every asker the same files (UL3); nothing of a third party sees the requests (UL4); what it records, for how long, and who can read it is written down and is what the notice says (UL1, N6). A program can check the first three from outside, and should.

The list gains what follows (changed after the legal review):

- **The points of UL1, looked at on the host itself.** No address in any log, the fault log among them; totals for each day and each file, and no record of a single request that was answered; no count of addresses in any form (UL2); no lookup of where an address is; nothing joined to another record; and, written down, how long the totals and the fault log are kept.
- **The agreement with a hosting company, if one runs the host.** A written agreement about what the company does with what reaches its machines exists before the first own request is shipped, and it has gone to a qualified lawyer before it was accepted (question 6 of [section 15](#15-for-the-owner-and-for-the-lawyer)).
- **The rule of UL1 is in that agreement,** and it is the rule that the notice states (N6).
- **A note on the host's certificate:** who issues it, and how the host presents it. On some systems a check of the certificate can lead to a question to its issuer ([section 3.6](#36-requests-the-system-makes-for-the-browser), N14). The note goes to the writers of the notice.
- **A request without `User-Agent` is answered** like any other (UC2). This line is this document's own, for the change to UC2: it is tried from outside, with the bytes of section 5.1.

## 13. What this needs from the engine and the window

The code was read on `dev` at commit `5c55487e4e` and looked up again at `0cea1c991d`, as in section 3.4, on 11 December 2026. It was read, not run, and only the files named were looked at.

| Needed for | What was found | What is missing |
| --- | --- | --- |
| UR2: a door that sends only the three requests | The embedding interface has no way to make a request that is not a page's: `NetworkManager` in `components/servo/network_manager.rs` offers the cache and a switch for being offline, and nothing that makes a request, and `CoreResourceMsg::Fetch` in `components/shared/net/lib.rs` carries a page's request | The door itself. Either a small client of its own inside the window, or a new way into the engine's network code that adds nothing. Which of the two is for whoever builds it to choose, with the security review the roadmap asks for |
| UC2, UC3: three header fields, and no `User-Agent` (changed after the legal review: four, one of them `User-Agent`) | The engine's loading of pages adds more: the language of the system (`set_default_accept_language` and `get_current_locale` in `components/shared/net/lib.rs`, which reads the system's locale); a user agent with the system, the kind of processor and the engine's version (`UserAgentPlatform::to_user_agent_string` in `components/config/prefs.rs`); `Sec-Fetch` fields (`append_the_fetch_metadata_headers` in `components/net/http_loader.rs`); and its own list of encodings (`set_default_accept_encoding`) | A request without them. The last column of section 12.2 shows what the checker makes of a request with them |
| UC4: nothing carried over | Pages' requests take cookies from the jar (`set_request_cookies`) and validators from the cache (`append_cache_data_to_headers`), both in `http_loader.rs`. The settings of secure connections are made in `components/net/connector.rs`; nothing there turns off the taking up of earlier connections, and what the library does when nothing is said was not looked up. Connections are kept for reuse (`pool_max_idle_per_host`) | No jar, no cache, no tickets and no kept connections for the door |
| UC7: the same road as pages | The engine takes a proxy from the environment or its preferences, both read in `components/net/door.rs`. The window has no proxy setting | A proxy setting, when the browser gets one, that the door reads as well |
| UW: a clock for checks, and the time of the last one | Nothing. The window sets no storage directory and has no settings ([docs/shell.md](../shell.md#what-is-there-and-what-is-not)) | A profile to keep the time of the last check that worked, the times of the last four tries (UW8) and the serial number of the last index; a timer; a source of random numbers |
| UO: two switches | No settings exist (#79) | The two settings of section 14, a default for each that the build sets (UO2), and the date each was turned on by its person (UO7; changed after the legal review: the default and the date are new) |
| UV6, UV7: lists | No blocker and no lists are in the tree (section 3.4) | The blocker; the lists file in every build; the makers' job that builds it |
| UR7: no start page that is fetched | `preck-shell` opens `about:blank`. `servoshell` opens `https://www.servo.org`, which its command line puts in the place of an address that was not given (section 3.4) | A start page of its own for anything handed to people. In `servoshell` that means another value where the command line falls back, and another `homepage` for the systems that read it |
| UT2, UT3: watching from outside | The headless program's smoke test already runs a local server and reads what it received ([docs/headless.md](../headless.md#the-smoke-test)) | A stand-in host that speaks `https:` and records how each connection was made; a clock that a test can move |

Two things were found in passing that are not this document's subject. The engine's user agent for pages ends in `Firefox/153.0`, while the roadmap commits the browser to naming itself honestly ([follow-up 9](#16-proposed-follow-ups)). And whether the engine connects to anything when it starts, before a page is asked for, cannot be settled by reading; the first-run screen's section 14 says the same, and UT8 would show it.

## 14. Settings this specification needs

| Setting | Values | Default | Where a person changes it |
| --- | --- | --- | --- |
| `updates.automatic` | `on`, `off` | Set for each release, for this switch by itself, and the same in both modes (UO2): `off` in a new profile until a qualified lawyer's written answer to question 1 of section 15 exists, and after that `on` or `off` as the release has it. In a profile made by a version without the checks, `off` until its person turns it on, having been asked once (UN3). Absent in a copy that someone else updates (UO8). (Changed after the legal review: this cell used to begin "`on` in a new profile, in both modes") | Settings, About; and once on the welcome page, where the default is off (UO7) |
| `blocking.update_lists` | `on`, `off` | The same, for this switch by itself, except that every copy has it (UO8; changed after the legal review: this cell used to read "The same") | Settings, Privacy and protection, with blocking; and once on the welcome page, where the default is off (UO7) |
| The time of the last check that worked; the times of the last four tries; the serial number of the last index used | | none | Nowhere. About shows the first ([section 10.1](#101-about)). The browser writes them into the profile for its own use (UW8, UV3), and they are sent to nobody (UC3) |
| For each of the two switches, the date it was turned on by its person (changed after the legal review: a new row) | a date, or none | none | Nowhere. The browser writes it when the person turns the switch on, and takes it out when the person turns the switch off (UO7). It is kept in the profile and sent to nobody (UC3) |

The names are proposals for #79, which owns how settings are named and stored. Neither setting is one of the four that a protection mode sets ([section 7.1 of the first-run screen](first-run.md#71-what-each-mode-sets)), so switching the mode never touches them. There is no setting for the host, for the key, or for how often a check is made. Whether Settings shows the date beside its switch is #79's ([follow-up 20](#16-proposed-follow-ups); changed after the legal review: a new sentence).

## 15. For the owner, and for the lawyer

**No decision is needed to merge this document.** It is a specification of something that cannot be built until there is a host. Six things are the owner's to know or to settle before the first own request is shipped. (The orchestrator has since decided on all six, in [a comment on #176](https://github.com/Preckster/project-sisu/issues/176#issuecomment-7610684598); the notes are marked where a rule changed with a decision or with the legal review.)

1. **There is no host, and a host costs money and care.** It needs a name (the roadmap lists the domain as an open question), machines or a hosting company that serves a few files, and a key for signing that is kept somewhere else. Until there is one, no own request is shipped: the browser then asks its makers nothing, the sentence on the screen is true without more, and a person gets a newer version only by fetching it themselves. [Finding 4 of the UX direction](ux-direction.md#9-findings-about-the-plan) says that updates are needed before any public release of the full browser. There is a second reason not to add the checks later: people who already use the browser by then have to be asked before either check is on for them (UN3). (Changed after the legal review: a new profile is asked as well, on the welcome page, for as long as a check is off by default. What is left of this reason is that a profile that exists has no welcome page to be asked on, and where it is asked instead is still to be specified.)
2. **What the host records is the owner's to settle** with whoever runs it (UL1). This document recommends no addresses kept beyond what serving needs, and totals for each day only. The notice cannot be finished without it (N6). (Changed after the legal review: the recommendation is now rule UL1.)
3. **Whether a check is on by default is set for each release** (UO2). (Changed after the legal review, by a decision of the orchestrator that issue #233 records: this note used to say that both checks are on by default, on this document's recommendation, and it named UO7 as the other course.) Until a qualified lawyer has answered question 1 in writing, a release goes out with both checks off, and the welcome page asks about both (UO7). That course is honest, and it has a price: a copy whose person leaves the question unanswered gets no update by itself, and nothing reminds them (UO5). A written answer before the first release that is meant for people would settle which course that release takes. Engaging a lawyer is the owner's to do.
4. **Whether the lists may be served from the makers' host depends on their licences** (UV7), which the roadmap says are still to be checked. (Changed after the legal review of the blocker's lists, #252.) For the six lists of the first lists file they have been (see UV7). This document recommends leaving out a list that may not be passed on, in preference to fetching it from its writer's host, which would bring a third party into every copy's day.
5. **The makers will be able to count requests** (UL2), and this document recommends saying so in the notice. (Changed after the legal review: the notice says so, and UL2 now says what is counted: requests, never addresses.)
6. **The sentence on the screen** (section 11.3) is true of what the browser sends and silent on the address. Whether it stays as it is, is the owner's and the lawyer's to decide. The row of the comparison that says "Nothing" is sent to the makers is not true as worded once a check exists, and two more words would mend it. The four recommendations there need no decision. (Changed after the legal review: the row has had its two words since #218; the first of the four recommendations is now rule UN4, and rule UN5 is new.)

**Questions for the lawyer.** They are questions, and this document does not answer them. (Changed after the legal review: the table has a column for the status of each question, and one that says where this document changed. This paragraph used to add that rule UO7 and section 11.3 say what would change with the answers.) The team's legal counsel has been through all seven (#176). Its memo is kept privately; [its comment on #176](https://github.com/Preckster/project-sisu/issues/176#issuecomment-7615269998) gives the status of each question, which the table repeats. "Answered" means that the review gives an answer that the specification can be built against. "For a qualified lawyer" means that the question is put to a qualified lawyer, and that no check is on by default in a release until there is a written answer (UO2). The review was made by the team's legal counsel, and not by a qualified lawyer.

| # | Question | Status | In this document |
| --- | --- | --- | --- |
| 1 | May the two checks be on from the first start without the person having been asked, given what a request holds (section 5), what the host can learn (section 8) and that each can be switched off (section 9)? | For a qualified lawyer | Until the written answer exists, a release goes out with both checks off and the question of UO7 on the welcome page (UO2). The answer is asked for each check by itself, and is kept with the comparison (point 5 of section 11.4) |
| 2 | If not: is the course of UO7 enough, and does turning a switch on in Settings, or choosing it on the welcome page, count as having been asked? | Answered | UO7 and its conditions; the date on which a switch was turned on, in section 14 |
| 3 | May the sentence "neither sends anything about you to the makers of this browser", and the row "Sent to the makers of this browser: Nothing", stand beside a daily request from which the host sees the address? If not, which changes: the sentence, or the notice beside it? | Answered | UN4 and UN5 |
| 4 | Which of the facts of section 11.1 does the short notice on step 1 have to say, and which may be left to the full text? | Answered | UN4 names them |
| 5 | What may the host record, and for how long (N6)? Does the count of requests (N8) need saying? | Answered | UL1 and UL2. N6 can be supplied only when there is a host |
| 6 | If a hosting company runs the host: what has to be agreed with it, and what does the notice say about it? | Answered. The hosting agreement goes to a qualified lawyer when a hosting company is chosen | UL4, and the list of UT10 |
| 7 | Do the lookup of the host's name and the system's own checking of its certificate (N14) belong in the notice? | Answered | No rule is changed. UT10 gains a note on the host's certificate |

## 16. Proposed follow-ups

When this document was merged none had been filed. Since then the orchestrator has filed #218 for items 1 and 18, which is closed, #219 for item 8, #220 for item 9, #221 for item 5, #222 for item 7 and #223 for item 12; item 2 is with #79. Items 19 to 23 were added after the legal review, and none of them has been filed.

1. **For the first-run screen's specification:** the last row of its section 5.4, the sentence under the table of its section 7.2, the row of FX5 and its follow-up 17 can now point here. The row of its comparison, "Sent to the makers of this browser", should read "Sent about you to the makers of this browser" (section 11.3). Its test FT2 should say for how long it watches the browser on the welcome page: in the run in which the screen is finished, nothing is sent in the first 10 minutes, and a check follows within 70 unless the computer sleeps in that time or both switches are off (UW3, and what UW4 says of that run).
2. **For #79, settings:** the two switches, their notes and the lines of section 10.3; "Check now"; the line after 14 days without a check (UV4); a way for an administrator to set both switches for every account on a computer; and where and how a person is asked whose profile was made by a version without the checks (UN3). (Changed after the legal review: that asking keeps to the conditions of UO7. A switch that an administrator turns on is on neither by default nor by its person's act, and has no date. The specification of settings does not let a file turn on a check that is off by default until the lawyer has answered ([its rule EA9](ux/settings.md#81-the-rules)). Where a check is on by default its file can hold the check on against the person's own value, and that case is put to the lawyer there as well (question 1 of [its section 16](ux/settings.md#16-for-the-owner-and-for-the-lawyer)).)
3. **For #78, the welcome page:** its sentence about the makers is the sentence of section 11.3; and the place where both checks would be offered if UO7 comes into force. (Changed after the legal review: UO7 is the course of every release until the written answer exists. Item 19 says what the page needs.)
4. **For the privacy notice (#172):** the comparison of section 11.4 with the drafts, and fact N6 from the owner.
5. **The updater:** how a package is installed; how the index is written and signed; where the key is kept and how it is replaced; how it can be shown that everybody got the same index (UL3); what a copy from a zip does; whether a large download should wait on a connection that is paid for by volume; whether a broken download may be taken up again after all (UC9). By the roadmap this is reviewed as security-critical. (Changed with the updater, #221.) Taken up by [the specification of the updater](updater.md).
6. **The door:** a small package of its own with tests UT1 to UT3, and the choice between a client of its own and a new way into the engine's network code (section 13).
7. **The blocker:** the form of the lists file; the makers' job that builds it; the licences of the lists (note 4 of section 15); and that the blocker is asked about every request of section 3.5, the engine's additions included.
8. **The engine's own window in the Windows test download:** started by hand, it loads its project's website, `https://www.servo.org` (section 3.4). Either it starts on a blank page, or it is left out of anything that is meant for people (UR7, UT8). For the first, changing the setting `homepage` is not enough: on a desktop the address comes from the value that the command line falls back on (`CmdArgs` in `ports/servoshell/prefs.rs`), so that value has to change, and `homepage` with it for the systems that read it.
9. **The engine's user agent** ends in `Firefox/153.0` (section 13). The roadmap's commitment to an honest name needs its own piece of work.
10. **The stand-in host and the watcher** that UT2, UT3, UT5, UT7 and UT8 share with test FT2 of the first-run screen and test T1 of the address field, with a clock that a test can move.
11. **For #177, crash reports:** a report is asked for, and is not an own request. It should never ride on a check, and it should not go through the door.
12. **A relay** between the browser and the host, so that the makers do not see addresses at all (section 8.2). (Looked into in #223: [the research note on a relay](relay.md) compares five options and recommends one. Nothing is built, and no rule of this document has changed.)
13. **For #81, the usability test:** what people take "sends nothing about you to its makers" to mean; whether they find the two switches; whether "the internet address" is understood.
14. **The host:** the list of UT10, and what is agreed with a hosting company. (Changed after the legal review: the list is longer, UL1 is a rule, and the hosting agreement goes to a qualified lawyer when a hosting company is chosen.)
15. **A proxy setting** for the browser, which the door follows (UC7).
16. **Rows for what comes later** (section 3.8), each before it is built (UR4).
17. **Delete the model** in `docs/design/own-requests/model/` when tests UT1 to UT4 and UT6 exist.
18. **For the UX direction:** its principle 4 ends "Only what the person asks for goes out." The three own requests are what goes out unasked, and the principle should name them (UR6). (Taken up in #218.)
19. **For #78, the welcome page** (changed after the legal review: a new item): the question of UO7, for each check that is off by default, with its six conditions and the drawing of section 10.4; the page's own words round it, among them where "Check now" is found, which the line for "off" names; what becomes of the question where the browser was started with an address and the welcome page is behind the page that was asked for ([rule FH3 of the first-run screen](first-run.md#9-from-the-screen-to-the-welcome-page)); and rule UN5, by which the sentence about the makers is not used there alone. The welcome page that is built today has the sentence and no question. It is in a build without a door, where UN2 allows that, and it has to change before a build has one.
20. **For #79, settings** (changed after the legal review: a new item; taken up in the same pull request, in [a section of that specification](ux/settings.md#changed-with-own-requests)): the usual value of each of the two switches in a new profile is the default of the release (UO2), which is off for both until the written answer exists; what putting all settings back does to them then; and whether Settings shows the date on which a switch was turned on (UO7).
21. **For the UX direction** (changed after the legal review: a new item): its section 5.13 lists what is on the welcome page, and has two optional things there. The question of UO7 is a third, for as long as a check is off by default.
22. **For whoever writes the website and the notes of a release** (changed after the legal review: a new item): the sentence about the makers is not used alone there either (UN5).
23. **For #81, the usability test, and for the updater** (changed after the legal review: a new item): what a release that goes out with both checks off does for a person who never answers the question, or never saw it because the welcome page was behind the page they asked for. UO5 keeps the browser quiet about a switch that is off, and the line of UV4 is shown only while a switch is on, so such a copy says nothing about growing old. Whether that is right should be tried with people before such a release is meant for the public.

## 17. Assumptions and limits

- **Nothing here has been built, and no host exists.** The three requests, the index, the timing and the words are a design. The tables of sections 3.2, 5.3, 6.3, 7.2, 8.3, 9.2, 9.3, 9.4, 10.3, 11.1, 12.2 and 12.3, the table of questions of section 15, the requests of section 5.1, the index of section 6.1 and the three drawings come from a model in another language than the browser's.
- **This document is not legal advice and contains no legal text.** The legal review (#172) asked for it; the review's reasoning is kept privately and is not in it. The questions of section 15 are the author's guesses at what a lawyer will want to settle, and there may be others. They have since been through the legal review of #176's questions, which the team's legal counsel made, and not a qualified lawyer. What changed here after it is a set of rules about the browser and its host. None of it is legal wording, and the reasons of law behind it are not in this document.
- **The code was read, not run** (sections 3.4 to 3.7 and 13), at the two commits those sections name, and a search that finds nothing does not prove that nothing is there. No program was watched on a network for this document. Test UT8 exists because of that.
- **What Windows or macOS do when they check a certificate was not observed.** That they may ask the issuer is taken from the library's own description[13] and from Mozilla's description of the like in Firefox.[5]
- **What other browsers do** is taken from their makers' pages and from one study, read on 11 December 2026. Nothing was seen running, so the mark (seen), which the sibling documents use, appears nowhere in this one. The study measured the browsers of early 2020 (dated 24 February 2020, updated in March).[1] Firefox's documentation of its update process is headed "Written April 2018".[2] Tor Browser's design document is dated 15 June 2018 and describes a check that Tor Browser may no longer make.[4] The description of Google's protocol bears no date of its own; it says that the updater "launched on Windows with this version of the protocol in May 2011".[3] The standards are of June 2022,[9][14] August 2018[10] and January 2024.[11] The framework's specification was last changed on 8 October 2026.[12] The pages of Mozilla Support, LibreWolf and uBlock Origin bear no date that was relied on.[5][6][7] Neither do Brave's page and the library's.[8][13] A statement about another product is a statement about its page on that day.
- **Nothing is claimed about Chrome.** The protocol quoted in section 5.4 is that of Google's published updater; which fields a given browser sends today was not looked at.
- **Judgements, not findings:** one host and one door (UR2, UR3); HTTP/1.1 and three fields (UC2; that no `User-Agent` is sent is a decision of the orchestrator, and no longer a judgement of this document); 64 kB (UC6); whole files only (UC9); one lists file for everybody, served by the makers (UV6, UV7); 14 days (UV4); every number of section 7: 24 hours, up to 6 more, 10 to 70 minutes, 72 hours, 1 to 5 minutes, 1 to 2 hours, four tries, up to an hour more; that a copy which has never checked waits 10 to 70 minutes after any start, and counts as long overdue only when the computer wakes or a switch is turned on, and then not in the run of the first-run screen (UW4); that the drawn part of a wait is drawn anew at a start, and not kept (UW5, UW8); that a kept time which lies later than the clock is taken as the present moment (UW8); that "Check now" is held back neither by the pause nor by the count of tries, and is counted (UW5), and that it fetches a package when the switch for updates is off (UO4); reading principle 4 of the UX direction as a rule about the interface (UR6); that both checks would be on wherever that may be done (UO2; which default a release has is no longer a judgement of this document); no reminder when a switch is off (UO5); that the date of UO7 is taken out again when its switch is turned off, that the question shows the line for "off" as Settings does, that a fault log may name the fault, the file and the time, and what counts as a fault (UL1); "the internet address" for the IP address, every other word of section 10.3, and notes of several sentences; that the makers' count of requests is worth saying (UL2); the line about `User-Agent` in the list of UT10. (Changed after the legal review: "which facts the short notice should say" stood here as a judgement. It is rule UN4 now.)
- **Once a day at a random moment limits what a record of addresses shows; it does not remove it.** Section 8.1 says what remains.
- **The waits of section 7 go by the computer's clock.** UW8 says what the browser does when the clock has been put back. A clock that is put forward makes the kept times look older than they are, and can bring checks closer together than the rules say. Nothing here prevents that, and it changes nothing in what a request holds.
- **A site can tell roughly how new a copy's lists are** by what is blocked, and so whether `blocking.update_lists` has been off for long. Like the mode ([rule FP3 of the first-run screen](first-run.md#73-the-rules)), it is one more thing that sets one browser apart from another. Nothing here hides it.
- **Not built, not tried, not specified** (changed after the legal review: a new item, for #233): nothing of the question on the welcome page has been built or tried with a person, and no written answer to question 1 exists. Whether a server, or a service in front of one, refuses a request that has no `User-Agent` was not tried; that some do is this document's assumption, and the list of UT10 has a line for it. What a release does whose default for a check has gone from on to off, with a switch that is on only because that was the default, is not specified (UO2). Nor is it specified from which day the 14 days of UV4 are counted in a copy whose switch is first turned on long after its first start, or which date the line of UV4 then names.
- **The made-up values** are the host `updates.example.org`, the addresses under it, the index of section 6.1 with its versions, lengths and long numbers, index number 411, the dates of March 2027, the days, the times and the draws of section 7.2, the addresses and the moments of section 8.3, the releases of section 9.3, the dates of section 9.4, the four copies of section 12.2 and the values in their last column, and the version, the dates and the times in the drawings.

## Sources

Each was fetched on 11 December 2026. Under each source stand the sentences this document relies on, copied from the page and compared with the page's text by a program. That check shows the sentence was on the page. Whether it supports what is said here is the author's reading.

<!-- sources: generated from the ledger -->

- [1] https://www.scss.tcd.ie/Doug.Leith/pubs/browser_privacy.pdf — Douglas J. Leith, Trinity College Dublin: Web Browser Privacy: What Do Browsers Say When They Phone Home? (24 February 2020, updated March 2020)
  - "We measure the connections to backend servers made by six browsers"
  - "To inspect the content of a connection we use mitmdump"
  - "Each test is repeated multiple times to allow evaluation of changes in request identiﬁers across fresh installs."
  - "that changes between requests, across restarts and/or across fresh installs is ﬂagged as a potential identiﬁer"
  - "browser untouched for around 24 hours (with power save disabled on the user device) and record network activity"
  - "logging an IP addtress/proxy location once a day has much less potential to be revealing than logging one every few minutes"
  - "During startup no perisistent identifers are transmitted by Brave."
- [2] https://raw.githubusercontent.com/mozilla-firefox/firefox/main/toolkit/mozapps/update/docs/InAppUpdateProcess.md — Firefox source documentation: In-App Update Process
  - "Written April 2018"
  - "An update check is initiated shortly after Firefox launches."
  - "Balrog uses this information to determine what XML data to send in response."
  - "substitution and communicates to the server information about the system and the currently installed version of Firefox"
  - "On my system, this becomes: https://aus5.mozilla.org/update/6/Firefox/61.0a1/20180419100148/WINNT_x86_64-msvc-x64/en-US/nightly/Windows_NT 10.0.0.0.16299.371 (x64)"
- [3] https://raw.githubusercontent.com/google/omaha/main/doc/ServerProtocolV3.md — Google Omaha: Omaha Protocol (V3)
  - "Omaha launched on Windows with this version of the protocol in May 2011."
  - "However, as user IDs can be used to track users across days, Omaha Client only supports them on an opt-in basis."
  - "The server responds for each app either that an update is available, or that there is no update available, or that an error was encountered."
  - "In client-regulated counting, the client transmits with each request the number of days since the previous time it sent a message."
  - "The number of PST8PDT calendar days since the app was first installed."
- [4] https://2019.www.torproject.org/projects/torbrowser/design — The Tor Project: The Design and Implementation of the Tor Browser (15 June 2018)
  - "check uses Tor to download the file https://www.torproject.org/projects/torbrowser/RecommendedTBBVersions"
  - "and searches that version list for the current value for the local preference"
  - "have patched the updater to avoid sending OS and Kernel version information as part of its update pings"
  - "complains to the user after 48 hours go by without a successful response from the server"
- [5] https://support.mozilla.org/en-US/kb/how-stop-firefox-making-automatic-connections — Mozilla Support: How to stop Firefox from making automatic connections
  - "This article explains various reasons why Firefox may make a connection to the Internet and how you can stop it from doing so, if you wish."
  - "Firefox occasionally checks to see if any updates are available for itself and for your search engines. The ability to disable Firefox update checking was removed years ago."
  - "Advanced users and IT administrators can use a policy to disable Firefox update checks."
  - "Disabling update checking is not recommended and will leave you open to security vulnerabilities that get fixed in newer versions."
  - "This may involve communicating with a third-party status provider specified by the certificate"
- [6] https://librewolf.net/docs/faq — LibreWolf: Frequently asked questions
  - "Yes, but they aren't in any way privacy invading and they were carefully evaluated."
  - "uBlock Origin (uBO): To update its blocking lists that protect against ads, trackers, and malicious domains."
  - "It should however be noted that LibreWolf does not have auto-update capabilities, and therefore it relies on package managers or users to apply them."
- [7] https://github.com/gorhill/uBlock/wiki/Dashboard:-Filter-lists — uBlock Origin wiki: Dashboard: Filter lists
  - "This option is checked by default (recommended)."
  - "Filter lists are automatically updated according to expiration time defined by:"
  - "or every 5 days by default."
  - "(105) seconds after uBO (your browser) is started"
  - "When a filter list gets updated using a newer version from its remote location"
- [8] https://github.com/brave/brave-browser/wiki/Deviations-from-Chromium-%28features-we-disable-or-remove%29 — Brave browser wiki: Deviations from Chromium (features we disable or remove)
  - "Services We Proxy Through Brave Servers"
  - "Google does not receive any information about which client is performing these requests (not even your IP address)."
  - "Requests for component updates are proxied"
- [9] https://www.rfc-editor.org/rfc/rfc9110.txt — IETF: RFC 9110, HTTP Semantics (June 2022)
  - "A user agent SHOULD send a User-Agent header field in each request unless specifically configured not to do so."
  - "A user agent SHOULD NOT generate a User-Agent header field containing needlessly fine-grained detail"
  - "An entity tag can be abused in ways that create privacy risks."
  - "Such an identifying tag would become a persistent identifier for as long as the user agent retained the original cache entry."
  - "If no Accept-Encoding header field is in the request, any content coding is considered acceptable by the user agent."
- [10] https://www.rfc-editor.org/rfc/rfc8446.txt — IETF: RFC 8446, The Transport Layer Security (TLS) Protocol Version 1.3 (August 2018)
  - "Clients SHOULD NOT reuse a ticket for multiple connections. Reuse of a ticket allows passive observers to correlate different connections."
- [11] https://www.rfc-editor.org/rfc/rfc9458.txt — IETF: RFC 9458, Oblivious HTTP (January 2024)
  - "reuse improves performance but provides servers with the ability to link requests that share a connection"
  - "Gateway Resource never sees the Client's IP address and that the Oblivious Relay Resource never sees plaintext HTTP message content."
- [12] https://theupdateframework.github.io/specification/latest — The Update Framework: Specification (last modified 8 October 2026)
  - "Rollback attacks. An attacker cannot trick clients into installing software that is older than that which the client previously knew to be available."
  - "Indefinite freeze attacks. An attacker cannot respond to client requests with the same, outdated metadata without the client being aware of the problem."
- [13] https://raw.githubusercontent.com/rustls/rustls-platform-verifier/main/README.md — rustls-platform-verifier: README
  - "Revocation support via verifying validity via OCSP and CRLs."
  - "\| Windows \| Windows platform certificate store \| Windows API certificate verification \| Yes \|"
  - "\| macOS (10.14+) \| macOS platform roots and keychain certificate \| macOS `Security.framework` \| Yes \|"
  - "\| Linux \| System CA bundle, or user-provided certs[^3] \| webpki \| No[^2] \|"
- [14] https://www.rfc-editor.org/rfc/rfc9112.txt — IETF: RFC 9112, HTTP/1.1 (June 2022)
  - "A client MUST send a Host header field (Section 7.2 of [HTTP]) in all HTTP/1.1 request messages."
  - "A client that does not support persistent connections MUST send the "close" connection option in every request message."

<!-- sources: end -->
