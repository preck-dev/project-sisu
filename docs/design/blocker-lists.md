<!-- Copyright (c) Preck.Dev

     This Source Code Form is subject to the terms of the Mozilla Public
     License, v. 2.0. If a copy of the MPL was not distributed with this
     file, You can obtain one at https://mozilla.org/MPL/2.0/. -->

# Specification: the blocker's lists: which lists, under which licences, in what file

- **Status:** the specification since its pull request (#244) was merged on 11 December 2026; changed once since (see "Changed after the legal review" below)
- **Date:** 11 December 2026
- **Changed:** 11 December 2026, after the legal review of #222's questions, which are the nine questions of section 12. Issue [#252](https://github.com/Preckster/project-sisu/issues/252) asks for thirteen changes. They are listed under [Changed after the legal review](#changed-after-the-legal-review), and each is marked "(changed after the legal review)" where it stands
- **Issue:** [#222](https://github.com/Preckster/project-sisu/issues/222)
- **Builds on:** [the specification of own requests](own-requests.md), request O2, rules UV5 to UV7 and UR3, sections 3.5 and 15 and its follow-up 7; decision 4 of [the orchestrator's comment on #176](https://github.com/Preckster/project-sisu/issues/176#issuecomment-7610684598); [the specification of the site button](ux/site-button.md), sections 6 and 12; [the specification of the first-run screen](first-run.md), rule FP2 and section 7.4; [the roadmap](../../ROADMAP.md#built-in-ad-blocking), "Built-in ad blocking"
- **Touches:** #179 (licences and notices), #221 (the updater), #79 (settings), #77 (the broken-site flow), #173 (the licence review), #248 (the blocker, which had no issue when this was written), and the makers' job, which has no issue yet

The browser blocks advertising and tracking with lists that other people write. [The specification of own requests](own-requests.md) says how a newer lists file reaches the browser: one file, from the makers' host, the same for everybody. It leaves open what is in that file. This document settles it: which lists, what each one's publisher says about passing it on, what form the file has, how the browser checks a file before it uses it, the job on the makers' side that builds it, and what the blocker does about the requests that the engine adds to a page by itself. Each rule has a short name (BL3, BC2, BQ4 and so on) so that code, tests and review comments can point at it. The names begin with B so that they cannot be confused with the rules of the other specifications.

**It contains no reasons of law, and no legal text of its author's.** For each list it says what the publisher says, in the publisher's words, with the place where they stand. Whether that is enough, and what it asks of the makers, is put as nine questions to the team's legal counsel in [section 12](#12-for-the-owner-and-for-the-legal-counsel). They are questions. This document does not answer them. (Changed after the legal review.) The legal counsel has since been through all nine. Its memo is kept privately and is not repeated here: where a rule changed, this document says what the rule now is, and nothing of the review's reasons. One kind of text in it is not its author's: the words of the notices in [section 6.3](#63-the-notices) and the sentences of the page of licences in [section 3.6](#36-what-the-browser-shows) are the legal counsel's, shown as examples. The opening words of this paragraph used to read "It contains no legal text and no reasons of law."

It is a specification for a browser that has no blocker, no lists and no host yet. Nothing in it has been built. The roadmap names a library for the blocker; this document does not choose one. Where it needed one to reason about the file, it assumed that library, and [section 5](#5-what-the-blocker-uses-of-a-list) says so and why. Where a number, a choice or a wording is a judgement and not a finding, the text says so, and [section 15](#15-assumptions-and-limits) collects those places.

## In brief

| Question | Answer |
| --- | --- |
| Which lists were looked at? | Fourteen: EasyList and EasyPrivacy, five lists of the uBlock Origin project, Peter Lowe's list, the lists of Disconnect that Firefox uses, DuckDuckGo's, AdGuard's base list, Brave's own, the EasyList Cookie List and a list of dangerous addresses ([section 3.2](#32-the-candidates)). |
| What do their publishers say about passing them on? | Ten state a licence that lets others pass the list on, on conditions the licence names. Two state a licence that forbids commercial use. For one, no licence was found. For one, the list's header names one licence and its publisher's licence page names two others ([section 3.3](#33-what-each-publisher-says)). |
| Which are in the file? | Six, and a short list of the makers' own: EasyList, EasyPrivacy, and four of the uBlock Origin project's lists. A list whose publisher does not clearly let others pass it on is left out ([BL3, BL4](#31-the-rules)). Peter Lowe's list is one of those, until its writer has been asked and has said in writing that it may be passed on (changed after the legal review: this used to read "until its writer or the legal counsel says otherwise"). |
| May those six be shipped today? | Not yet. The legal counsel has answered the questions of [section 12](#12-for-the-owner-and-for-the-legal-counsel) in writing. The things those answers ask for are now in this document: notices and the text of a licence in every lists file, the lists file as its own file in the package, and the rest of [Changed after the legal review](#changed-after-the-legal-review). None of it is built. A release goes out only with lists whose questions have written answers, once the things those answers ask for are done ([BL5](#31-the-rules)). (Changed after the legal review: this row used to say that the questions were with the legal counsel.) |
| Do the two protection modes use different lists? | No. Both read the same lists and use the same rules ([section 4](#4-the-two-modes)). |
| What is the lists file? | One file packed with gzip. Unpacked it is a line that names its form, a table of contents on one line, the notices of the lists, which end with the text of one licence (changed after the legal review: the notices are new), and then every list exactly as its publisher put it out, licence notice and all ([section 6](#6-the-lists-file)). Today the six lists together are about 6.0 MB, and about 1.9 MB packed ([section 3.4](#34-the-lists-counted)). |
| How does the browser check a file? | Its length and its SHA-256 are those that the signed index names. Then it is unpacked within a limit and its table of contents is read. The notices have to be there, and be the ones that the table of contents names (changed after the legal review). Every list has to be text with its licence and its copyright line named, the file may not be older than the lists in use, and a few example requests that the file carries have to come out as the file says ([section 7](#7-what-the-browser-checks-before-it-uses-a-file)). A file that fails is not used, and the blocker goes on with the lists it had. |
| What does the blocker do with a list? | In the first version it stops requests and lets requests go, and nothing else. Rules that would hide parts of a page, run a script in it or change an address stay in the file and are not used ([section 5](#5-what-the-blocker-uses-of-a-list)). |
| Who builds the file? | A job on the makers' machines, once a day. It fetches each list from its publisher, checks it, holds back a list that looks wrong, writes the notices from its table (changed after the legal review), and hands the file's length and SHA-256 to whoever signs the index ([section 8](#8-the-makers-job)). The browser never asks a publisher. |
| Is the blocker asked about the requests the engine adds by itself? | About each of the eight kinds that section 3.5 of own requests lists ([section 9](#9-what-the-blocker-is-asked)). By the engine's code as read, six of them are already covered at the place where the window can stop a request; two belong to features that are switched off today. |
| What is for the owner? | Five notes in [section 12](#12-for-the-owner-and-for-the-legal-counsel). The largest: the legal counsel has answered, and no list can be shipped until the things the answers ask for are built. The newest: three values in the notices are the owner's to give. (Changed after the legal review: there were four notes, and the largest said that the questions were put now, long before the blocker is built.) |

## Changed after the legal review

The team's legal counsel has been through the nine questions of [section 12](#12-for-the-owner-and-for-the-legal-counsel). Its memo is kept privately and is not in this repository. Issue [#252](https://github.com/Preckster/project-sisu/issues/252) lists thirteen changes that follow from the legal review of #222's questions. The table says what the specification now says for each, and where. No reason of law is given. The words of the notices and the sentences of the page of licences are the legal counsel's, and are shown as examples; everything else is this document's.

| # | Issue #252 names | What the specification now says | Where |
| --- | --- | --- | --- |
| 1 | BF2 | The unpacked file has a fourth part, the notices, between the table of contents and the lists. It is a part with the notices, ending with the text of the GNU General Public License, version 3. The number of the form stays 1 | [BF1, BF2](#61-the-rules), [section 6.2](#62-the-start-of-a-lists-file), [section 6.3](#63-the-notices) |
| 2 | BF4 | The table of contents names the length and SHA-256 of the notices. Each list's entry has its copyright line and the address of the files it is built from, and a second licence address where the list has one | [BF4](#61-the-rules), [section 6.2](#62-the-start-of-a-lists-file) |
| 3 | BF3 | Keeping every list byte for byte is also a condition of the lists' licences | [BF3](#61-the-rules) |
| 4 | BC5, BC6 | The lengths include the notices. A file without notices, or with other notices than its table names, is not used; nor is one whose notices are not text, or which holds a list with no copyright line. Five more worked files | [BC5, BC6](#71-the-rules), rows 25 to 29 of [section 7.2](#72-files-worked) |
| 5 | BL8, section 3.6 | The licence page shows for each list its copyright line, licence addresses and where its files are. One sentence says which rules the browser uses. The licence text can be shown with no network | [BL8](#31-the-rules), [section 3.6](#36-what-the-browser-shows) |
| 6 | BJ2 | The job's table has the copyright line, a second licence address where there is one, and the source address of each list. "Cleared" also means that the things the answers ask for are built | [BJ2](#81-the-rules), [section 8.2](#82-the-jobs-table) |
| 7 | BJ8 | The job writes the notices from its table and fixed words, and adds the licence text only if its SHA-256 is the expected one. If it cannot write them, it publishes nothing | [BJ8](#81-the-rules), [section 6.3](#63-the-notices), rows 17, 19 and 20 of [section 8.3](#83-the-job-worked) |
| 8 | BJ3 (or a new rule) | A new rule, BJ11: for each copy of a uBlock Origin list, the job records the state of the project's repository at that moment, and keeps up-to-date copies of that repository and of EasyList's | [BJ11](#81-the-rules), rows 18 and 21 of [section 8.3](#83-the-job-worked) |
| 9 | BJ9 | Each published file is kept while it or a release holding it is offered, and three years after; the job's record for ten years | [BJ9](#81-the-rules), [section 8.4](#84-what-is-kept-worked) |
| 10 | BJ10, BF6, and rule UV6 of `own-requests.md` | The lists file is a file of its own in the package, never built into the program. No compiled copy is in the package | [BJ10](#81-the-rules), [BF6](#61-the-rules), "the file inside the browser" in [section 2](#2-words-used-here), [BC2](#71-the-rules), [section 13](#13-settings-this-specification-needs), and [rule UV6 of own requests](own-requests.md#62-the-rules) |
| 11 | BT7 | The release check also finds the lists file as its own file, the notices in it, the licence text with the expected SHA-256, and the package's licence field naming the lists' licences where the format has one; and no PLACEHOLDER left | [BT7](#10-tests), [section 10.1](#101-the-checks-of-a-release-worked) |
| 12 | BL7 | Each line of the makers' own list that repeats another list's rule in order to withdraw it says where the rule comes from | [BL7](#31-the-rules), the last row of [section 5.3](#53-rules-at-work) |
| 13 | Section 12 | The table of questions has a column for the status of each: all nine are answered, and question 6 is open only if Disconnect's or DuckDuckGo's lists are ever wanted. Peter Lowe's list stays out until its writer has been asked and has said in writing that it may be passed on | [Section 12](#12-for-the-owner-and-for-the-legal-counsel), [BL5](#31-the-rules), [section 3.3](#33-what-each-publisher-says), [section 3.5](#35-what-a-release-may-hold), [follow-ups 8 and 9](#14-proposed-follow-ups) |

Other places said what these rules used to say, and were changed with them: the Status line and the line "Touches" at the top, the second paragraph of the introduction, six rows of "In brief", two rows of the table of section 1, the paragraph under the table of [section 3.2](#32-the-candidates), the paragraphs under the tables of sections 3.5, 6.2, 7.2 and 8.3, the opening of [section 5.3](#53-rules-at-work), the opening of [section 10](#10-tests) and test BT6, the notes of [section 12](#12-for-the-owner-and-for-the-legal-counsel), follow-ups 4, 5, 8, 9, 12 and 14 and three new ones, and eight items of [section 15](#15-assumptions-and-limits), three of them new. Each is marked where it stands, but for three kinds of place: the Status line and the line "Touches"; the notes in italics on follow-ups 1, 2, 7, 11 and 13, which say what was done elsewhere; and the notes in italics under the tables of sections 9.2, 9.3 and 11 and in two sentences of sections 9.1 and 9.4, which say what the engine has gained since issue #249. Those are not from the legal review. The tables and drawings that the model prints carry no mark in their rows, and the paragraph beside each says what changed: those of sections 3.5, 3.6, 5.3, 6.2, 7.2 and 8.3 changed, and those of sections 6.3, 8.4 and 10.1 are new. The model has the changes too, and its README says which.

In the same pull request, three follow-ups of [section 14](#14-proposed-follow-ups) that were this author's own to carry out were taken up in the sibling documents: follow-up 2 in [the site button](ux/site-button.md), follow-up 7 in [settings](ux/settings.md) and follow-up 13 in [own requests](own-requests.md). They do not come from the legal review, and are marked "(changed with the blocker's lists, #222)" where they stand there.

## 1. What issue #222 asks for, and where it is

| Issue #222 and its ticket ask for | Where |
| --- | --- |
| For each candidate list: its licence and whether it may be redistributed | [Section 3.2](#32-the-candidates) for the table; [section 3.3](#33-what-each-publisher-says) for each publisher's own words and their source; what is unclear is marked there and put to the legal counsel in [section 12](#12-for-the-owner-and-for-the-legal-counsel) |
| A list that may not be passed on is left out (decision 4 on #176) | [BL3](#31-the-rules); [section 3.5](#35-what-a-release-may-hold) |
| Which lists each protection mode uses | [Section 4](#4-the-two-modes): the same |
| The file's format | [Section 6](#6-the-lists-file) |
| How the browser checks it before use: signature, size, parse | [Section 7](#7-what-the-browser-checks-before-it-uses-a-file): BC1 to BC11, with twenty-nine worked files (changed after the legal review: there were twenty-four), and what is decided before a file is fetched |
| The makers' job that builds it | [Section 8](#8-the-makers-job) |
| That the blocker is asked about every request of section 3.5 of own requests, the engine's additions included | [Section 9](#9-what-the-blocker-is-asked); what the engine does today is in [section 11](#11-what-this-needs-from-the-engine-and-the-window) |
| Which library was assumed, and why | [Section 5](#5-what-the-blocker-uses-of-a-list), its first paragraph |
| No legal reasoning in the repository | Section 12 holds the questions and, for each, whether it has been answered; no answer's reasons are here (changed after the legal review: this used to read "Section 12 holds questions only") |

Two documents handed something to this one. The specification of settings has "A choice of blocking lists, or of a level of blocking" among the things it leaves out, to be looked at again "With #222": [BL6](#31-the-rules) keeps it left out. The specification of the site button leaves open, in its section 12, whether the window is asked about a request before a kept copy is used: [section 11](#11-what-this-needs-from-the-engine-and-the-window) says what the code shows.

## 2. Words used here

| Word | Meaning |
| --- | --- |
| A list | A text file of rules, written and published by people outside this project, that says which requests a blocker should stop. |
| A publisher | Whoever writes a list and puts it out. |
| A rule | One line of a list. |
| The lists file | One file that holds all the lists the blocker reads, as in [own requests](own-requests.md#2-words-used-here). |
| The table of contents | The one line near the start of a lists file that says which lists follow ([BF4](#61-the-rules)). |
| The notices | The text in a lists file, between the table of contents and the lists, that names for each list its copyright line, its licence and where its files are, and that ends with the text of the GNU General Public License, version 3 ([BF2](#61-the-rules); changed after the legal review: a new row). |
| The file inside the browser | The lists file that comes with the browser: a file of its own in the browser's package, beside the program and never built into it ([BJ10](#81-the-rules); changed after the legal review: a new row). |
| The makers, the host, the index, a check | As in [own requests](own-requests.md#2-words-used-here). There, "a check" is the fetching of the index and what follows it. The checks that the browser makes on a file are called "the checks of section 7" here, or by their names. |
| The makers' job, the job | The program on the makers' machines that builds the lists file ([section 8](#8-the-makers-job)). |
| The makers' own list | A short list that the makers write themselves and keep in the repository ([BL7](#31-the-rules)). |
| To pass a list on | To give copies of it to other people: here, to every copy of the browser, inside the browser's package and from the makers' host. |
| To stop, to let go | The first two answers of [the site button's rule SE2](ux/site-button.md#62-what-the-interface-needs-from-the-blocker): the request is not sent, or it is sent. |
| The legal counsel | The team's legal counsel, whose memos are kept privately and are not in this repository. |

## 3. The lists

### 3.1 The rules

**BL1. A list is in this document before it is in the file.** Every list that the lists file may hold has a row in [section 3.2](#32-the-candidates), with its licence as its publisher states it, and a paragraph in [section 3.3](#33-what-each-publisher-says) with the publisher's words and where they stand. A new list is added here first, in the pull request that adds it to the job's table ([BJ2](#81-the-rules)). A reviewer who finds a list in the file that is not in section 3.2 has found a bug. (Changed after the legal review.) A list of a publisher for whom the fixed words of the notices have no paragraph needs that paragraph too, in the same pull request ([BJ8](#81-the-rules)).

**BL2. The licence of a list is what its publisher says, where its publisher says it.** This document records two places for each list: the publisher's own licence page or licence file, and the licence line in the list's header, if it has one. It records the day both were read. It records the publisher's words and no reading of them. The job compares both with the record every day, and holds a list for which either has changed ([BJ4](#81-the-rules)).

**BL3. A list that its publisher does not clearly let others pass on is left out.** That is decision 4 on #176. Three cases count as "not clearly": no licence is stated for the list; the stated licence forbids commercial use; or the publisher's statements name different licences. Such a list is not in the lists file and not in the browser. It is never fetched by the browser from its publisher's host instead: the browser asks one host, the makers' ([rule UR3 of own requests](own-requests.md#4-the-rules-about-the-list)). It comes in only when its publisher or the legal counsel has made the matter clear, by a change to this document. (Changed after the legal review.) For Peter Lowe's list it is its writer alone who can: the list stays out until he has been asked and has said in writing that it may be passed on ([section 3.3](#33-what-each-publisher-says)).

**BL4. The first lists file holds six lists, and the makers' own.** They are EasyList, EasyPrivacy, and four lists of the uBlock Origin project: its filters for advertising, for privacy, for mending sites, and its quick fixes. That is a judgement. The reasons:

- **They are what the two blockers that people know are built on.** uBlock Origin's own table of lists has nine that are not marked `off`: its own five, EasyList, EasyPrivacy, the Online Malicious URL Blocklist and Peter Lowe's list (counted for this document from the table).[6] Brave writes that it "heavily uses the community-maintained EasyList, EasyPrivacy and uBlock Origin filter lists by default to block ads and trackers".[14]
- **The second four mend what the first two break.** The uBlock Origin project writes: "The EasyList-compatible fixes for high-traffic websites are added to uBO filters until they become added to EasyList."[5] A browser that some sites do not yet work in can least afford sites that its own blocker breaks.
- **Two publishers are few enough to keep watch on.** Each list is a file from outside that decides what the browser stops; [section 8](#8-the-makers-job) says what the job checks every day.

Four lists that may be passed on are not taken, and the table of section 3.2 says why for each. Two of them are lists of dangerous sites, which is another promise than blocking advertising and tracking; the roadmap has not placed it in a phase.

**BL5. A release goes out only with lists whose questions have been answered in writing.** Each list of the first file names, in section 3.2, the questions of [section 12](#12-for-the-owner-and-for-the-legal-counsel) that concern it. For the four lists that may be passed on and are not taken, the questions were not worked out, and none of the four could be shipped until they are. A lists file that goes into a release, or onto the host, holds a list only when each of its questions has a written answer from the legal counsel, or from a qualified lawyer where the counsel says that one is needed, and when what the answer asks for has been done. The row of the job's table says so ([BJ2](#81-the-rules)), and a release check reads it ([BT7](#10-tests)). (Changed after the legal review.) All nine questions have now been answered in writing. What the answers ask for is in this document, at the places marked "(changed after the legal review)"; none of it has been built, so it is still the case today that no list may be shipped: [section 3.5](#35-what-a-release-may-hold) works that through. This used to read "No question has been answered today, so today no list may be shipped". Test builds are not releases. The job builds a second file for them, from every row of its table, cleared or not ([BJ2](#81-the-rules)); that file goes to no host and into no release, and BT7 is the check that keeps it out.

**BL6. Both protection modes use the same lists.** [Rule FP2 of the first-run screen](first-run.md#73-the-rules) says that a mode does not "change what the blocker blocks", and its section 7.4 gives the two reasons. This document keeps to it: User-friendly and Privacy first read the same lists file, use the same kinds of rule and ask the blocker about the same requests ([section 4](#4-the-two-modes)). There is no choice of lists and no level of blocking in Settings. If people can one day choose among lists, the choice is made on the computer from the one file, as [rule UV6 of own requests](own-requests.md#62-the-rules) already says, and it is a change to this document first.

**BL7. The makers' own list mends, and does nothing else.** The makers keep one short list of their own in the repository, under the project's licence. It holds three things only: rules that let a request go, so that a site which another list breaks can be mended on the day it is found; rules that withdraw a rule of another list that stops; and the rule for the made-up name on which the file's own examples are tried ([BF5](#61-the-rules)). It never stops a request to a real host, and it never withdraws a rule that lets a request go. So nothing in it can make the browser stop a request to a real host that the other lists let go, and the makers cannot use it against anyone. It never lets a request go in anybody's favour: each rule names, in a comment, the issue of the site it mends, and is changed by pull request like any file. (Changed after the legal review.) The makers' own list can withdraw another list's rule only by repeating it. Each line that repeats another list's rule in order to withdraw it says, in the comment before it, where the rule comes from: the list, and in brackets that list's licence, beside the issue. The made-up list of the model has one: `! #9998 (a made-up issue): withdraws a rule of EasyList (GPL-3.0-or-later OR CC-BY-SA-3.0), which took the pictures out of shop.example`, before the line `||pictures.example^$badfilter`. [Principle 7 of the UX direction](ux-direction.md#51-principles) forbids choices made in the project's favour, and a paid exception would be one. What is mended here is also reported to the writers of the list that broke the site, so that the rule can be taken out of this list again. The uBlock Origin project says of its own lists: "It is preferred to fix filter issues in EasyList."[5]

**BL8. The browser says whose lists it uses.** For every list in the file that is in use, the page of licences and notices (#179) shows its name, its copyright line, its licence, the address where its publisher states that licence and a second licence address where the list has one, where the list was fetched from and on which day, and where the files are that the list is put together from ([section 3.6](#36-what-the-browser-shows)). The makers' own list has no line for its files: they are where the list itself is, in the browser's repository. One sentence says which of a list's rules this browser uses. It has to stay true, so it changes in the pull request that brings a further kind of rule into use ([BK3](#51-the-rules)). The text of the GNU General Public License, version 3, can be shown from the page with no network: from the package's licence texts, or from the notices of the lists file in use, which end with it. It is never fetched. (Changed after the legal review: the copyright line, the second address, the place of the files, the sentence and the licence text are new. The copyright line stands where the page used to say "By" and the publisher's name.) The browser reads these from the file's table of contents, so the page is true of the lists that are blocking at that moment, and stays true when newer lists arrive. The name is also what the list behind "Show" may give after a blocked address ([rule SL8 of the site button](ux/site-button.md#81-the-rules)).

### 3.2 The candidates

The table was printed by a small model of the rules, which is in [blocker-lists/model](blocker-lists/model/README.md) with its output; so were the other tables that say so below. "May others pass it on?" is what the publisher's own statement says, as section 3.3 quotes it. It is not a finding of law.

| List | What it is for | Licence, as its publisher states it | May others pass it on? | In the first lists file? | Questions of section 12 |
| --- | --- | --- | --- | --- | --- |
| EasyList | advertising | GNU General Public License version 3 or later, or Creative Commons Attribution-ShareAlike 3.0 Unported or later, at the user's choice | Yes, on the licence's conditions | **yes** | 1, 2, 3, 4, 9 |
| EasyPrivacy | tracking | The same two licences as EasyList | Yes, on the licence's conditions | **yes** | 1, 2, 3, 4, 9 |
| uBlock filters | advertising | GNU General Public License version 3 | Yes, on the licence's conditions | **yes** | 2, 3, 4, 9 |
| uBlock filters – Privacy | tracking | GNU General Public License version 3 | Yes, on the licence's conditions | **yes** | 2, 3, 4, 9 |
| uBlock filters – Unbreak | mending sites that the other lists break | GNU General Public License version 3 | Yes, on the licence's conditions | **yes** | 2, 3, 4, 9 |
| uBlock filters – Quick fixes | mending, at short notice | GNU General Public License version 3 | Yes, on the licence's conditions | **yes** | 2, 3, 4, 9 |
| uBlock filters – Badware risks | dangerous sites | GNU General Public License version 3 | Yes, on the licence's conditions | no: it is a list of dangerous sites, and works by stopping the tab's own document, which this blocker never does (BQ5). Protection from dangerous sites has no place in the roadmap yet | not worked out: the list is not taken |
| Peter Lowe's Ad and tracking server list | advertising and tracking, by host | None found for the list | Not stated | no: not stated (BL3) | 5 |
| Disconnect's tracker protection lists, which Firefox uses | tracking, by host and by company | Creative Commons Attribution-NonCommercial-ShareAlike 4.0 International | Only for uses that are not commercial | no: only for uses that are not commercial (BL3). The licence apart: it is written in a form of its own, by company and category, for a blocker that works as Firefox's does; the six lists already cover its purpose | 6 |
| DuckDuckGo's tracker blocklists | tracking, by host and by company | Creative Commons Attribution-NonCommercial-ShareAlike 4.0 International | Only for uses that are not commercial | no: only for uses that are not commercial (BL3). The licence apart: as for Disconnect's lists: a form of its own, for another kind of blocker | 6 |
| AdGuard Base filter | advertising | GNU General Public License version 3 | Yes, on the licence's conditions | no: it would be a third publisher to keep watch on, for the purpose that EasyList already serves, and the copy that was counted is larger than EasyList and EasyPrivacy together | not worked out: the list is not taken |
| Brave's own lists | advertising and tracking, and mending | Mozilla Public License 2.0 | Yes, on the licence's conditions | no: they are written for Brave's browser and lean on replacement files and scripts that this blocker does not use at first (BK3). To be looked at again when the library is in the tree | not worked out: the list is not taken |
| EasyList Cookie List | consent banners | Its header names Creative Commons Attribution 3.0; its publisher's licence page names two other licences for its repository, and says that some lists may be under other conditions | Not clear: two statements | no: not clear: two statements (BL3). The licence apart: nearly all of it hides parts of pages, which this blocker does not do at first (BK3); and hiding consent banners is a promise of its own that no document makes | 7 |
| Online Malicious URL Blocklist | dangerous sites | Creative Commons Zero 1.0 and the MIT License, by its project's page | Yes, on the licence's conditions | no: as for Badware risks: dangerous sites are another promise, not yet placed in the roadmap | not worked out: the list is not taken |

Ten rows say "Yes, on the licence's conditions". What those conditions ask of the makers is not worked out in this document. For the six lists that are taken it is the subject of questions 1 to 4 and 9 of section 12; for the four that are not, nobody has asked yet. Three things the design does whatever the answers are: every list is in the file unchanged, with the header its publisher put on it ([BF3](#61-the-rules)); the browser names each list's publisher and licence (BL8); and the job keeps every file it has published ([BJ9](#81-the-rules)). Whether that is enough is part of those questions. (Changed after the legal review.) It was not all, and BL8 and BJ9 have themselves changed since that sentence was written. The answers ask for the things that [Changed after the legal review](#changed-after-the-legal-review) lists, first among them the notices in every lists file, with each list's copyright line and the text of one licence.

### 3.3 What each publisher says

Each was read on 11 December 2026. The headers of the lists were read by the script `measure.mjs` in the model's folder, and the licence line of each header is in the table of section 3.4.

- **EasyList and EasyPrivacy.** Their publisher's licence page says: "Unless otherwise noted, the contents of the EasyList repository (https://github.com/easylist) is dual licensed under the GNU General Public License version 3 of the License, or (at your option) any later version, and Creative Commons Attribution-ShareAlike 3.0 Unported, or (at your option) any later version." It goes on: "You may use and/or modify the files as permitted by either licence; if required, "The EasyList authors (https://easylist.to/)" should be attributed as the source of the material."[1] The header of each list points to that page. Of passing on, the first licence says that one "may convey verbatim copies of the Program's source code as you receive it, in any medium", provided that one publishes a copyright notice on each copy, keeps "intact all notices stating that this License and any non-permissive terms added in accord with section 7 apply to the code", keeps "intact all notices of the absence of any warranty", and gives "all recipients a copy of this License along with the Program".[2] The summary of the second says that one is free to "copy and redistribute the material in any medium or format for any purpose, even commercially", that one "must give appropriate credit, provide a link to the license, and indicate if changes were made", and, under the word ShareAlike: "If you remix, transform, or build upon the material, you must distribute your contributions under the same license as the original."[3] These are parts of the two texts, and each text has more. Which of the two the makers take the lists under, and what follows, is question 1.
- **The lists of the uBlock Origin project.** The header of each names the licence file of the project's repository, and that file is the GNU General Public License, version 3,[4] the first of the two licences quoted above.[2]
- **Peter Lowe's list.** No licence was found for it. The header of the list names a homepage and a policy and no licence. The homepage says: "Feel free to combine this list with yours or lists from other sites and put it up on the web, though!"[7] The same site has a page headed "The McRae General Public License", which says that it "applies to any work containing a notice placed by the copyright holder (that would be ME) saying it is uses the McRae General Public License", and that "it is strictly forbidden to redistribute or use the work in any manner that could possibly be construed as making anybody any money".[8] No such notice was found in the list or on its pages. Whether the sentence on the homepage is enough, and whether the other page bears on the list, is question 5. Until it is answered the list is left out (BL3). What is lost is counted in section 3.4. (Changed after the legal review.) Question 5 is answered. The list stays out until its writer has been asked and has said in writing that it may be passed on (BL3).
- **Disconnect's lists, which Firefox uses.** Mozilla writes that "Firefox's Enhanced Tracking Protection features rely on lists of trackers maintained by Disconnect", and adds: "Mozilla does not maintain these lists."[10] Disconnect says: "The Tracker Protection lists are licensed under the Creative Commons Attribution-NonCommercial-ShareAlike 4.0 International License."[9] The summary of that licence says: "You may not use the material for commercial purposes."[11] Whether this project's use would be commercial in that licence's sense is question 6. The list is left out (BL3). (Changed after the legal review.) The list stays out whichever way that question goes; question 6 is open only if this list or DuckDuckGo's is ever wanted. Section 3.2 gives a second reason, the licence apart, which is a judgement.
- **DuckDuckGo's tracker blocklists.** "DuckDuckGo Tracker Blocklists are licensed under the Creative Commons Attribution-NonCommercial-ShareAlike 4.0 International License."[12] The same as for Disconnect's lists.
- **AdGuard's base list.** Its header names the licence file of AdGuard's repository of lists, which is the GNU General Public License, version 3.[13]
- **Brave's own lists.** The licence file of their repository is the Mozilla Public License, version 2.0,[15] the licence of this project's own files.
- **The EasyList Cookie List.** Its header names the licence Creative Commons Attribution 3.0 (section 3.4). Its publisher's licence page, quoted above, names two other licences for the contents of the publisher's repository, and adds: "Please be aware that files hosted externally and referenced in the repository, including but not limited to subscriptions other than EasyList, EasyPrivacy, EasyList Germany and EasyList Italy, may be available under other conditions; permission must be granted by the respective copyright holders to authorise the use of their material."[1] Which of these holds for this list is question 7, and until it is answered the list is left out (BL3). (Changed after the legal review.) Question 7 is answered, and nothing here changes with it: the row of this list in section 3.2 is as it was.
- **The Online Malicious URL Blocklist.** Its project's page names its licences as "Creative Commons Zero v1.0 Universal and MIT License".[16] The same page names four sets of data that the list is made with, each on terms of its own. They were not looked into, since the list is not taken.

### 3.4 The lists, counted

Ten of the lists were fetched from their publishers on 11 December 2026 and counted by `measure.mjs`. Of AdGuard's base list, the copy was counted that AdGuard puts out for uBlock Origin, without the rules of EasyList. It counts lines with regular expressions; it is no blocking library, and a library will count somewhat differently. The numbers are there to give sizes: how large the file is, how much of each list the first version uses, and what leaving a list out costs.

| List | Bytes | Lines | Rules that stop a request | Rules that let one go | Rules that stop and name a copy | Rules of kinds that are not used | Lines of conditions | Licence line in its header |
| --- | --- | --- | --- | --- | --- | --- | --- | --- |
| EasyList | 2,172,106 | 83,142 | 57,196 | 751 | 8 | 24,909 | 0 | `https://easylist.to/pages/licence.html` |
| EasyPrivacy | 1,529,137 | 57,817 | 56,091 | 862 | 30 | 54 | 0 | `https://easylist.to/pages/licence.html` |
| uBlock filters | 1,940,755 | 26,308 | 3,701 | 1,825 | 657 | 17,865 | 725 | `https://github.com/uBlockOrigin/uAssets/blob/master/LICENSE` |
| uBlock filters – Privacy | 141,017 | 2,230 | 1,051 | 3 | 36 | 793 | 54 | `https://github.com/uBlockOrigin/uAssets/blob/master/LICENSE` |
| uBlock filters – Unbreak | 179,000 | 2,887 | 368 | 1,234 | 242 | 730 | 51 | `https://github.com/uBlockOrigin/uAssets/blob/master/LICENSE` |
| uBlock filters – Quick fixes | 72,275 | 451 | 64 | 22 | 14 | 266 | 32 | `https://github.com/uBlockOrigin/uAssets/blob/master/LICENSE` |
| uBlock filters – Badware risks (not in the first file) | 160,343 | 4,966 | 4,604 | 2 | 1 | 142 | 32 | `https://github.com/uBlockOrigin/uAssets/blob/master/LICENSE` |
| Peter Lowe's list (not in the first file) | 70,823 | 3,593 | 3,575 | 0 | 0 | 0 | 0 | none |
| EasyList Cookie List (not in the first file) | 910,182 | 26,238 | 1,692 | 431 | 0 | 23,320 | 2 | `http://creativecommons.org/licenses/by/3.0/` |
| AdGuard Base filter, in the copy without EasyList (not in the first file) | 4,459,788 | 73,405 | 20,765 | 3,541 | 696 | 32,321 | 0 | `https://github.com/AdguardTeam/AdguardFilters/blob/master/LICENSE` |

The six lists of the first file together: 6,034,290 bytes, and 1,860,252 bytes packed with gzip, which is 3.2 times less. Of their 172,835 lines, 124,155 are rules of the kinds the first version uses. The lines of conditions in uBlock filters: 301 that begin `!#if`, 123 `!#else` and 301 `!#endif`. Lines that ask for another file to be put in their place (`!#include`): 0 in the six lists, 1 in all ten. Rules with the option `webrtc`, in all ten lists: 0. Hosts in Peter Lowe's list: 3,575, of which 1,735 (49 in 100) are already stopped, for every kind of request, by a rule of the six lists that names the host or a host above it.

Three things follow from the table. The file is small: under 2 MB packed, where a limit of 16 MiB is set ([BC1](#71-the-rules)). The first version uses most of EasyList and EasyPrivacy, which are mostly rules that stop a request, and little of uBlock filters, which is mostly rules of kinds that are not used at first ([section 5.2](#52-the-kinds-of-rule)); its rules that let a request go are what it is taken for. And nearly half of the hosts in Peter Lowe's list are already stopped by the six lists, so leaving it out costs less than its size suggests; the count is a low one, since it looks only for rules that name a host and nothing more.

### 3.5 What a release may hold

| Answered in writing | What the answers ask for | Lists the file may hold | Lists it may not hold yet | May a release with a blocker go out? |
| --- | --- | --- | --- | --- |
| None | not built | none | EasyList; EasyPrivacy; uBlock filters; uBlock filters – Privacy; uBlock filters – Unbreak; uBlock filters – Quick fixes | no: there is no list to block with (BL5) |
| Questions 2, 3, 4 and 9 | built | uBlock filters; uBlock filters – Privacy; uBlock filters – Unbreak; uBlock filters – Quick fixes | EasyList; EasyPrivacy | yes, with those lists alone |
| Questions 1, 2, 3, 4 and 9 | built | EasyList; EasyPrivacy; uBlock filters; uBlock filters – Privacy; uBlock filters – Unbreak; uBlock filters – Quick fixes | none | yes |
| All nine | not built | none | EasyList; EasyPrivacy; uBlock filters; uBlock filters – Privacy; uBlock filters – Unbreak; uBlock filters – Quick fixes | no: there is no list to block with, since the things the answers ask for are not built (BL5) |
| All nine | built | EasyList; EasyPrivacy; uBlock filters; uBlock filters – Privacy; uBlock filters – Unbreak; uBlock filters – Quick fixes | none | yes |

(Changed after the legal review.) The fourth row is today: all nine questions have written answers, and the things those answers ask for are not built. The first row was today when this document was written, and the column "What the answers ask for" is new. That column says "built" for a list when what the places marked "(changed after the legal review)" now say has been built for it, and the checks of test BT7 other than its first pass on a build that holds it; the row of the job's table then records it as "cleared" ([BJ2](#81-the-rules)). The model fails if today's row holds a list. Questions 1 to 4 and 9 concern the six lists; questions 5 to 7 concern lists that are left out, and question 8 the replacement files of [section 5.2](#52-the-kinds-of-rule). A list that BL3 leaves out does not come in because every question has been answered: it comes in when its row in section 3.2 can say that it may be passed on, which for Peter Lowe's list only its writer can bring about (BL3), and that is a change to this document.

### 3.6 What the browser shows

The page of licences and notices belongs to #179, and its place in Settings to [the specification of settings](ux/settings.md#57-about). This is what it has to hold for the lists, read from the table of contents of the file in use. The example was printed by the model from its made-up lists file. (Changed after the legal review.) The example has changed. Its opening paragraph, the sentence about which rules are used and the words "The files it is put together from" are the legal counsel's wording; how the lines are laid out is a proposal for #179. The makers' own list has no such sentence and no line for its files, which are where the list itself is. The word PLACEHOLDER stands where a value is the owner's to give, and no release goes out while one is left ([BT7](#10-tests)). The last line is a button.

```text
Blocking lists

The blocker reads lists that other people write. They are not part of the browser's program: each is a separate work under its own licence, and is here exactly as its publisher put it out. Their publishers have nothing to do with this browser and have not approved it. The lists come without any warranty, to the extent the law permits. You may copy them and pass them on as their licences allow.

EasyList
  Copyright (c) The EasyList authors (https://easylist.to/)
  Licence: GNU General Public License version 3 or later, or Creative Commons Attribution-ShareAlike 3.0 Unported or later, at your choice. Its publisher says so at https://easylist.to/pages/licence.html
  Its second licence: https://creativecommons.org/licenses/by-sa/3.0/
  From https://easylist.to/easylist/easylist.txt, as it was on 2027-03-02. Passed on unchanged. This browser uses its rules that stop a request or let one go, and no others.
  The files it is put together from: https://github.com/easylist/easylist

uBlock filters
  Copyright (c) The uBlock Origin project and the contributors to its lists (https://github.com/uBlockOrigin/uAssets)
  Licence: GNU General Public License version 3. Its publisher says so at https://github.com/uBlockOrigin/uAssets/blob/master/LICENSE
  From https://ublockorigin.github.io/uAssets/filters/filters.min.txt, as it was on 2027-02-27. Passed on unchanged. This browser uses its rules that stop a request or let one go, and no others.
  The files it is put together from: https://github.com/uBlockOrigin/uAssets

The makers' own list
  Copyright (c) PLACEHOLDER: the registered name of the makers
  Licence: Mozilla Public License 2.0 (https://mozilla.org/MPL/2.0/)
  From the browser's repository, as it was on 2027-03-02.

[Show the GNU General Public License, version 3]
```

The texts of the licences themselves are shipped with the browser, as #179 asks for every part. (Changed after the legal review.) The lists need one text that the browser's own files do not: the GNU General Public License, version 3, as it stands at `https://www.gnu.org/licenses/gpl-3.0.txt`.[2] On 11 December 2026 that file was 35,149 bytes long, and its SHA-256 was `3972dc9744f6499f0f9b2dbf76696f2ae7ad8af9b23dde66d6af86c9dfb36986`. The text is whole and unchanged wherever it stands: among the package's licence texts, and at the end of the notices of every lists file ([BF2](#61-the-rules)). The Mozilla Public License 2.0, for the makers' own list, is in the package already. Of the Creative Commons licence that EasyList and EasyPrivacy are also offered under, the page and the notices give the address and not the text. This paragraph used to end "Which texts the lists need is part of question 1."

### 3.7 Beside the others

No browser was run for this document. What others do is taken from their own files and pages, read on 11 December 2026.

| Question | What others do | Ours |
| --- | --- | --- |
| Which lists are used from the start? | uBlock Origin's table of lists has nine that are not marked `off`, among them EasyList, EasyPrivacy and Peter Lowe's list.[6] Brave "heavily uses the community-maintained EasyList, EasyPrivacy and uBlock Origin filter lists by default".[14] Firefox's protection relies "on lists of trackers maintained by Disconnect".[10] | EasyList, EasyPrivacy, four lists of the uBlock Origin project, and the makers' own (BL4) |
| Who writes the lists? | Mozilla says of the lists Firefox uses: "Mozilla does not maintain these lists."[10] Brave keeps lists of its own beside the community's.[14] | Others write them; the makers' own list only mends (BL7) |
| Does the maker's blocker run scripts that a list names? | The library the roadmap names "uses uBlock Origin-compatible resources for scriptlet injection and redirect rules",[20] and has a way to "limit the risk of third-party lists having access to powerful scriptlets".[19] | Not in the first version ([BK3](#51-the-rules)) |

## 4. The two modes

| Protection mode | Lists the blocker reads | Kinds of rule it uses | Requests it is asked about |
| --- | --- | --- | --- |
| User-friendly | EasyList; EasyPrivacy; uBlock filters; uBlock filters – Privacy; uBlock filters – Unbreak; uBlock filters – Quick fixes; the makers' own list | those of section 5.2 | those of section 9 |
| Privacy first | EasyList; EasyPrivacy; uBlock filters; uBlock filters – Privacy; uBlock filters – Unbreak; uBlock filters – Quick fixes; the makers' own list | those of section 5.2 | those of section 9 |

The two rows are the same on purpose (BL6), and the model fails if they differ. What a mode does change is in [section 7.1 of the first-run screen](first-run.md#71-what-each-mode-sets): four settings, none of them the blocker's. The switch `blocking.enabled` and the list of sites where blocking is off are the same in both modes too ([section 13 of the site button](ux/site-button.md#13-settings-this-specification-needs)).

## 5. What the blocker uses of a list

**The library that was assumed.** This document does not choose the library that matches requests against rules. To reason about what a lists file must hold, it assumed the one the roadmap names: `adblock`, Brave's library, in version 0.13.7, which was the newest on 11 December 2026. The reasons are that the roadmap names it, that [the site button's specification](ux/site-button.md#62-what-the-interface-needs-from-the-blocker) already shows how its answers fit the interface, and that it reads the syntax in which all six lists are written: its own page lists "uBlock Origin syntax extensions" among what it offers.[20] Its documentation and four files of its published source were read, and the whole of that source was searched for four words (BK4). It was not built or run. Nothing in sections 6 to 9 needs this library: another one that reads the same syntax would be handed the same file.

**Chosen since (issue #248).** The blocker was built with this library, behind the crate `preck-blocker`, after it had been compared with a small matcher of our own; the choice, the alternatives and what was measured are in [decision record 0005](../decisions/0005-blocker-library.md). The reading of conditions (BK4) was tried there: the library does take `!#if`, `!#else` and `!#endif` for comments, as read below, and the crate works the conditions out before the library sees a list.

### 5.1 The rules

**BK1. In the first version the blocker stops requests and lets requests go.** Those are the first two answers of [the site button's rule SE2](ux/site-button.md#62-what-the-interface-needs-from-the-blocker), which says that a blocker giving only those two "is enough". The kinds of rule that lead to them are used; [section 5.2](#52-the-kinds-of-rule) lists every kind.

**BK2. A rule that this version cannot read is skipped.** It is not guessed at, and it does not make the list unusable. The lists are written for several blockers and gain new kinds of rule over the years; a file that today's browser reads has to be readable by last year's too ([BF1](#61-the-rules)). The assumed library works this way: "Filters that cannot be parsed successfully are ignored."[18]

**BK3. A kind of rule that is not used is skipped on the computer, and stays in the file.** The lists are in the file unchanged ([BF3](#61-the-rules)), so they hold rules that hide parts of pages, run scripts in pages, change addresses and add security policies. The first version uses none of them. A rule that stops a request and names a harmless copy to give the page in its place is used as a rule that stops: the request is not sent, and no copy is given. The assumed library does the same when it has no copies to give; its code says: "It's acceptable to pass no redirection if no matching resource is loaded."[22] Each further kind comes in by a change to this document first, with a test of its own, because each one lets a file from outside do more to a page.

**BK4. A rule under a condition is used only if the condition holds for this browser.** The lists of the uBlock Origin project put some rules between a line such as `!#if env_mobile` and a line `!#endif`, sometimes with a line `!#else` between the two; section 3.4 counts these lines. A rule after `!#if` is used only if the condition is true of this browser, and a rule after `!#else` only if it is not. Which names are true is a short table for whoever builds the blocker to set, and to add to this document. Where a condition cannot be read, neither side is used. The assumed library does not do this by itself: a search of every file of its published source for `#if`, `#else`, `#endif` and `#include` found nothing, so by reading it takes such a line for a comment and the rules on both sides for ordinary rules. The browser therefore works the conditions out before it hands a list to the library. That was read, not tried ([BT2](#10-tests)).

**BK5. A list gives the browser nothing to run and nothing to fetch.** In the first version no rule makes the browser run code, load a file or contact an address. A line that asks for another file to be put in its place (`!#include`) is not followed; none of the six lists has one (section 3.4). The worst that a bad list can do is stop too much, which breaks sites, or stop too little. The checks of sections 7 and 8 are there for the first, and the switch in the site button's panel is the person's own remedy for it.

### 5.2 The kinds of rule

| A rule that says | For example | Used in the first version? | What the blocker answers | Why |
| --- | --- | --- | --- | --- |
| Stop a request | `||ads.example^` | yes | Stop it | This is what the blocker is for |
| Let a request go that another rule would stop | `@@||ads.example/player.js` | yes | Let it go | Without these, the rules that stop break sites |
| Narrow either of those: by what the request is for, by whose page asks, or to another site only | `$script,third-party,domain=news.example` | yes | as the rule it narrows | A rule without its limits would stop more than its writer meant |
| Withdraw another rule, or put a rule beyond exceptions | `$badfilter`, `$important` | yes | as the rule it changes | They are how a list's writers correct a rule |
| Stop a request and hand the page a harmless copy | `$redirect=noop.js` | the stop, not the copy | Stop it; no copy is given | The copies are files of another project's program (question 8 of section 12). The request is stopped all the same (BK3) |
| Name a harmless copy for a request that another rule stops | `$redirect-rule=noop.js` | no | none | It stops nothing by itself, and no copy is given |
| Send a request with part of its address removed | `$removeparam=utm_source` | no | Let it go, unchanged | The site button's rule SE2 allows it; each further answer gets its own change to this document, and its own tests |
| Add a security policy to a page | `$csp=script-src 'self'` | no | none | It changes what a page may do, and is no answer of SE2 |
| Hide a part of a page | `##.ad-banner` | no | none | The site button's rule SE5 allows it later. It needs a way into the page that was not looked for |
| Run a script of the blocker's inside a page | `##+js(set-constant, ads, false)` | no | none | The scripts are another project's program (question 8), and each can change what a page does |
| Change a page's text or an answer before it is read | `##^script:has-text(ads)`, `$replace=...` | no | none | As for scripts |
| Anything this version of the browser cannot read |  | no | none | A rule that is not understood is skipped, and never guessed at (BK2) |

The examples are in the syntax of the lists. The names `ads.example` and `news.example` are made up.

### 5.3 Rules at work

Twenty-one questions put to the model's blocker, which was built from three made-up lists: one that stands for EasyList, one for uBlock filters, and the makers' own. The model reads a condition only if it is one name, with or without `!` before it; the two rows before the last belong to [BQ9](#91-the-rules). (Changed after the legal review.) The last row is new, and there were twenty: the makers' own list withdraws a rule of the model's EasyList, and says where that rule comes from ([BL7](#31-the-rules)).

| The page asks for | As | The page is | The blocker answers | Why |
| --- | --- | --- | --- | --- |
| `https://ads.example/a.js` | script | `https://news.example/` | stop | A rule that stops: `||ads.example^` |
| `https://ads.example/player.js` | script | `https://news.example/` | let go | A rule that lets go: `@@||ads.example/player.js` |
| `https://ads.example/needed.js` | script | `https://shop.example/` | let go | A rule of the makers' own list lets it go (BL7) |
| `https://ads.example/forced.js` | script | `https://news.example/` | stop | A rule lets it go, and a rule with `$important` puts the stop beyond that |
| `https://banners.example/b.png` | image | `https://news.example/` | stop | `||banners.example^$third-party`, asked for by another site |
| `https://banners.example/b.png` | image | `https://banners.example/` | let go | The same rule; the page is of the same site |
| `https://widgets.example/w.js` | script | `https://news.example/` | stop | `||widgets.example^$script,domain=news.example`, on a page of that site |
| `https://widgets.example/w.js` | script | `https://shop.example/` | let go | The same rule; the page is of another site than the rule names |
| `https://tracker.example/t.js` | script | `https://news.example/` | stop | A rule that stops and names a copy: the stop is used, and no copy is given (BK3) |
| `https://tracker.example/pixel.gif` | image | `https://news.example/` | let go | A rule with `redirect-rule` only names a copy for a request that another rule stops, and none does; the rule above is for scripts |
| `https://metrics.example/m?id=7` | xhr | `https://news.example/` | let go | A rule that would change the address is not used (BK3); the request goes out unchanged |
| `https://mobile-only.example/x.js` | script | `https://news.example/` | let go | The rule stands under a condition that does not hold (BK4) |
| `https://not-mobile.example/x.js` | script | `https://news.example/` | stop | The rule stands after the `!#else` of that condition, and so is used (BK4) |
| `https://two-names.example/x.js` | script | `https://news.example/` | let go | The rule stands under a condition that this model cannot read (BK4) |
| `https://other-names.example/x.js` | script | `https://news.example/` | let go | The rule stands after the `!#else` of that condition: neither side of a condition that cannot be read is used (BK4) |
| `https://old.example/x.js` | script | `https://news.example/` | let go | The rule was withdrawn by `$badfilter` |
| `https://later.example/x.js` | script | `https://news.example/` | let go | The rule has an option this version cannot read, and is skipped (BK2) |
| `https://example.org/app.js` | script | `https://example.org/` | let go | No rule names it |
| `stun:stun.ads.example:3478` | other | `https://news.example/` | let go | A call's server, by its own address: the model's blocker, like the assumed library, answers only for addresses that begin with `http` or `ws` |
| `https://stun.ads.example/` | other | `https://news.example/` | stop | The same server, asked about by its host (BQ9): `||ads.example^` |
| `https://pictures.example/p.png` | image | `https://shop.example/` | let go | A rule of EasyList stops it, and the makers' own list withdraws that rule and says which list it comes from (BL7) |

## 6. The lists file

### 6.1 The rules

**BF1. One form, for every version of the browser.** The index names one lists file for everybody ([rules UV1 and UV6 of own requests](own-requests.md#62-the-rules)), and the request for it is the same from every copy ([its rule UC1](own-requests.md#52-the-rules)). So the file that is published today has to be readable by every version of the browser that is still in use. The form of this section is therefore meant to stay. What is new comes inside it: a new kind of rule in a list, which older versions skip (BK2), or a new entry in the table of contents, which older versions do not look at. A second form would need a second file in the index. That would be a change to own requests under [its rule UR4](own-requests.md#4-the-rules-about-the-list), and the request would then show which generation of the browser a copy is. (Changed after the legal review.) The notices of BF2 are a change to the form itself, and the form keeps the number 1 all the same. No browser that reads lists has gone out yet, so there is no copy anywhere that could take a file with notices for a file it knows. That is a judgement. Once a release has gone out, a change of this kind needs a second form.

**BF2. A packed file with four parts.** (Changed after the legal review: there were three, and the notices are new.) The file is packed with gzip. Unpacked, it is:

1. one line, `blocker-lists 1`, which names the form;
2. one line that is the table of contents, written as JSON;
3. the notices: text in UTF-8 that names, for each list in the file, its copyright line, its licence and where its files are, and that ends with the text of the GNU General Public License, version 3, whole and unchanged ([section 6.3](#63-the-notices));
4. the lists, one after another, with nothing between them.

Each of the first two lines ends with a line feed. The notices begin straight after the second line, and the first list begins straight after the last byte of the notices; the table of contents gives the lengths (BF4). The licence text makes the unpacked file 35,149 bytes longer; packed alone it is 12,091 bytes (`measured.json`), which is what it adds, roughly, to a packed file of about 1.9 MB (changed after the legal review: the place of the notices and the two numbers of the licence text are new in this paragraph). gzip is used because the engine's tree already holds a library that unpacks it (`flate2` in `Cargo.lock`), and because the request asks for the file as it is ([`Accept-Encoding: identity`, rule UC2 of own requests](own-requests.md#52-the-rules)), so a file that is not packed would cost three times the traffic (section 3.4).

**BF3. Every list is in the file as its publisher put it out.** Byte for byte, from its first line to its last: nothing is taken out, nothing is added, and nothing is put in another order. The header of a list, with its title, its version and its licence line, is part of it and stays. Which rules are used is decided on the computer (BK1 to BK4), and not by cutting the list. Three things are gained: the header that each publisher put on its list reaches every copy; anyone can take a list out of the file and compare it with the publisher's own; and a later version of the browser that uses a further kind of rule finds the rules already there. (Changed after the legal review.) Keeping every list byte for byte is also a condition of the lists' licences. So this is not a rule to relax in order to save space or time: a change to it goes to the legal counsel before it becomes a change to this document.

**BF4. The table of contents says what is in the file.** It holds the number of the form; the date of the file, which is the date the index gives for it; the length of the notices in bytes and their SHA-256; and for each list, in the order in which the lists follow: a short name for programs, its name, its publisher, its copyright line, its licence, the address where that licence is stated, a second licence address where the list has one, where the list came from, the address of the files it is built from, when this copy of it was first fetched, its length in bytes and its SHA-256. It also holds the examples of BF5. (Changed after the legal review: the length and SHA-256 of the notices, the copyright line and the address of the files are new. So is the second licence address, which only a list with two licences has, and which the page of BL8 shows. In the file they are the entry `notices`, with `length` and `sha256`, and the entries `copyright`, `files_at` and `second_licence_at` of a list; [section 6.2](#62-the-start-of-a-lists-file) shows them.) The job writes nothing else into it, and nothing about any copy or any person: the file is the same for everybody ([rule UL3 of own requests](own-requests.md#82-the-rules)). An entry that a version of the browser does not know is not looked at (BF1).

**BF5. The file carries its own examples.** The table of contents holds up to 32 example requests, each with the answer the blocker must give: stop, or let go. There is at least one of each. They use two made-up names that end in `.invalid`, one of which the makers' own list stops (BL7), and `example.org`. The browser tries them after it has read the lists ([BC8](#71-the-rules)). A file whose lists can be read, and which all the same stops everything or nothing, is caught by its own examples on the computer, by the version of the blocker that is about to use it.

**BF6. The file is not the library's own compiled form.** The assumed library can write out what it has built from the lists and read it back faster. Its documentation says of that form: "There is no guarantee that later versions of the format will be deserializable across minor versions of adblock-rust; the format is provided only as a caching optimization."[17] A form that changes with the library cannot be the one file for every version (BF1). A browser may keep such a compiled copy in the profile, made on the computer from a lists file that passed every check, and never fetched. If the compiled copy does not load, it is made again. Whether the first version needs one depends on how long building takes at a start, which was not measured. (Changed after the legal review.) No compiled copy is in the browser's package, and none is on the host: the makers pass on the lists file and nothing made from it, and the only compiled copy is the one that a browser makes for itself. Nor is the lists file compiled into anything: in the package it is a file of its own ([BJ10](#81-the-rules)).

**BF7. The file has no signature of its own.** It is used only if its length and its SHA-256 are those in the index, and the index is signed ([rules UV2 and UV5 of own requests](own-requests.md#62-the-rules)). One signature and one key are enough, and how they are made and kept is the updater's design (#221).

### 6.2 The start of a lists file

```text
blocker-lists 1
{
  "format": 1,
  "date": "2027-03-02",
  "notices": {
    "length": 3016,
    "sha256": "a7c0424b1ae11d1843d134a9b423f138d26ea70ca78bd2ba2f3fa07885ded548"
  },
  "lists": [
    {
      "id": "easylist",
      "name": "EasyList",
      "publisher": "The EasyList authors (https://easylist.to/)",
      "copyright": "Copyright (c) The EasyList authors (https://easylist.to/)",
      "licence": "GNU General Public License version 3 or later, or Creative Commons Attribution-ShareAlike 3.0 Unported or later, at your choice",
      "licence_at": "https://easylist.to/pages/licence.html",
      "second_licence_at": "https://creativecommons.org/licenses/by-sa/3.0/",
      "source": "https://easylist.to/easylist/easylist.txt",
      "files_at": "https://github.com/easylist/easylist",
      "fetched": "2027-03-02T04:00:12Z",
      "length": 192,
      "sha256": "90d4b1c239d537ffdff768c441d4a518e26399fb947b49b4d46da800d3dd54fb"
    },
    {
      "id": "ublock-filters",
      "name": "uBlock filters",
      "publisher": "The uBlock Origin project (https://github.com/uBlockOrigin/uAssets)",
      "copyright": "Copyright (c) The uBlock Origin project and the contributors to its lists (https://github.com/uBlockOrigin/uAssets)",
      "licence": "GNU General Public License version 3",
      "licence_at": "https://github.com/uBlockOrigin/uAssets/blob/master/LICENSE",
      "source": "https://ublockorigin.github.io/uAssets/filters/filters.min.txt",
      "files_at": "https://github.com/uBlockOrigin/uAssets",
      "fetched": "2027-02-27T04:00:15Z",
      "length": 650,
      "sha256": "42e33b4ff6defa705b8024bc119385a505655daf99b105cb21742c999ad31c7f"
    },
    {
      "id": "own",
      "name": "The makers' own list",
      "publisher": "The makers of this browser",
      "copyright": "Copyright (c) PLACEHOLDER: the registered name of the makers",
      "licence": "Mozilla Public License 2.0",
      "licence_at": "https://mozilla.org/MPL/2.0/",
      "source": "the browser's repository",
      "files_at": "PLACEHOLDER: the address of the repository",
      "fetched": "2027-03-02T04:00:00Z",
      "length": 455,
      "sha256": "a986882606f78428a3cf79574e68f124809f3ce4b32663389bcef95bfebd8a78"
    }
  ],
  "examples": [
    {
      "address": "https://stopped.lists-check.invalid/a.js",
      "for": "script",
      "page": "https://example.org/",
      "answer": "stop"
    },
    {
      "address": "https://let-go.lists-check.invalid/a.js",
      "for": "script",
      "page": "https://example.org/",
      "answer": "let go"
    },
    {
      "address": "https://example.org/style.css",
      "for": "stylesheet",
      "page": "https://example.org/",
      "answer": "let go"
    }
  ]
}
NOTICES FOR THE LISTS IN THIS FILE

This file holds filter lists that other people write, and one short list
... the rest of the notices (section 6.3), which end with the licence text ...
[Adblock Plus 2.0]
! Title: EasyList
! Licence: https://easylist.to/pages/licence.html
||ads.example^
... the rest of EasyList, then the other lists, each as it was fetched ...
```

This is the unpacked file. Every value is made up, and the three lists are a few lines each. The table of contents is one line in the file; it is drawn over several here so that it can be read. (Changed after the legal review.) The drawing has changed: it has the entry `notices`, the new entries of each list, and the first lines of the notices before the first list. The values that say PLACEHOLDER are the owner's to give ([note 5 of section 12](#12-for-the-owner-and-for-the-legal-counsel)).

### 6.3 The notices

(Changed after the legal review: this section is new.) These are the notices of the lists file of section 6.2, as the model's job wrote them. The words are the legal counsel's, from the legal review of #222's questions: this document did not write them, and does not change them. Three things in them are values that only the owner can give, and say PLACEHOLDER until then: the registered name of the makers, the address of the repository, and an address to which questions about the lists can go.

```text
NOTICES FOR THE LISTS IN THIS FILE

This file holds filter lists that other people write, and one short list
written by the makers of this browser. Each list stands in this file exactly
as its publisher put it out, on the day that the table of contents names for
it: nothing was taken out, nothing was added, and nothing was put in another
order. Each list is a separate work under its own licence. Standing in one
file with the others changes the licence of none of them. The licences of the
lists apply to the lists. They do not apply to the browser, which is a
separate work under the Mozilla Public License 2.0.

You may copy each list and pass it on, changed or unchanged, as its licence
allows. Nothing in this file, and no terms of the makers of this browser,
limits what those licences allow.

The lists come WITHOUT ANY WARRANTY, to the extent permitted by applicable
law; without even the implied warranty of MERCHANTABILITY or FITNESS FOR A
PARTICULAR PURPOSE. See sections 15 and 16 of the GNU General Public License
below. The publishers of the lists have nothing to do with this browser and
have not approved it.

EasyList
  Copyright (c) The EasyList authors (https://easylist.to/)
  Licensed, at your choice, under the GNU General Public License, version 3 or
  any later version, or under the Creative Commons Attribution-ShareAlike 3.0
  Unported licence or any later version.
  Where its publisher says so: https://easylist.to/pages/licence.html
  The GNU General Public License, version 3: at the end of these notices.
  The Creative Commons licence:
  https://creativecommons.org/licenses/by-sa/3.0/
  Copied unchanged from: https://easylist.to/easylist/easylist.txt
  The files it is put together from: https://github.com/easylist/easylist

uBlock filters
  Copyright (c) The uBlock Origin project and the contributors to its lists
  (https://github.com/uBlockOrigin/uAssets)
  Licensed under the GNU General Public License, version 3.
  Where its publisher says so:
  https://github.com/uBlockOrigin/uAssets/blob/master/LICENSE
  The GNU General Public License, version 3: at the end of these notices.
  Copied unchanged from:
  https://ublockorigin.github.io/uAssets/filters/filters.min.txt
  That is the form in which its publisher puts the list out for blockers.
  The files it is put together from, with every comment, are in the folders
  "filters" and "templates" of https://github.com/uBlockOrigin/uAssets

The makers' own list
  Copyright (c) PLACEHOLDER: the registered name of the makers
  Licensed under the Mozilla Public License 2.0.
  The licence: https://mozilla.org/MPL/2.0/
  From the browser's repository: PLACEHOLDER: the address of the repository

Questions about the lists in this file and their licences go to the makers of
this browser at PLACEHOLDER: an address for such questions.

------------------------------------------------------------------------

[here follows the text of the GNU General Public License, version 3, whole and unchanged: 35,149 bytes]
```

How the job puts them together is [rule BJ8](#81-the-rules). The opening words are fixed. Each list that is in the file has one paragraph, in the order of the file, and a list that is not in the file has none: a file with the lists of the uBlock Origin project alone names no Creative Commons licence. A paragraph has one form for each publisher, and the values of the list's row go into it; EasyPrivacy has the form of EasyList, and the three other lists of the uBlock Origin project that of uBlock filters. No line is longer than 78 characters, and an address is never cut, so a long one stands on a line of its own. The licence text follows the dividing line, byte for byte. The model's file ends with a stand-in of one line in the place of the text, so that the model's folder holds no copy of the licence; the last line of the drawing says how long the real text is.

The browser does not read into the notices. It checks that they are there, that they are the ones the table of contents names and that they are text ([BC5 and BC6](#71-the-rules)), and it can show them. To show the licence text by itself (BL8) it may look for the last dividing line of the notices and show what follows it; if it does not find the line, it shows the notices whole. That line is the only thing it looks for in them. That it looks no further is a judgement: a check of their wording in the browser would turn a later change of the words into a file that older versions refuse ([BF1](#61-the-rules)). The job and the release check read them instead (BJ8, [BT7](#10-tests)).

## 7. What the browser checks before it uses a file

### 7.1 The rules

The checks are made in this order, each on the whole file before the next, and the first one that fails ends them. They are made on every lists file before the blocker reads it: one that was just fetched, the one kept in the profile, and the one inside the browser.

**BC1. Its length.** The file is as long as the index says, and no longer than 16 MiB. The door stops reading at the length that the index names ([rule UC6 of own requests](own-requests.md#52-the-rules)). The 16 MiB are a judgement: about nine times today's file. A file that the index names as longer is not fetched at all ([section 7.4](#74-before-a-file-is-fetched)).

**BC2. Its SHA-256.** It is the one the index names ([rule UV5 of own requests](own-requests.md#62-the-rules)). This is the check that ties the file to the makers' signature (BF7). For the file inside the browser, the length, the SHA-256 and the date are written into the browser when it is built. (Changed after the legal review: it is these three values that are written into the program. The file itself is a file of its own in the package, BJ10.) For the file kept in the profile, they are the ones it was accepted with, kept beside it. Checking the kept file again at each start finds a file that a failing disk or a broken write has damaged. It does not protect against someone who can write into the profile, who can change the file and what is kept beside it; the assumed library says of its own stored form: "A local rewrite of the stored file is outside this crate’s threat model."[17]

**BC3. It unpacks, within a limit.** It is a gzip file, and unpacked it is no longer than 64 MiB. A small file can be made that unpacks to a very large one, so the limit is kept while unpacking, not afterwards. The 64 MiB are a judgement: about eleven times today's lists.

**BC4. Its first line.** It is `blocker-lists 1`. A file that begins `blocker-lists` with another number is in a form this version does not know, and is not used; BF1 is there so that this does not happen.

**BC5. Its table of contents.** It can be read, and so can every entry of it that this version uses. It names at least one list and at most 32, and at most 32 examples. Its date is the one the index names. It names the notices, with their length and their SHA-256. The lengths it gives fit the file exactly, the notices included: the notices and then the lists, one after another, end where the file ends. The notices have the SHA-256 it gives, and so has each list. An entry that this version does not know is not looked at (BF1). (Changed after the legal review: the lengths include the notices, and a file without notices, or with other notices than its table names, is not used.)

**BC6. The notices and every list can be shown and are text.** Each list has a name, a publisher, a copyright line, a licence, the address where that licence is stated, a line that says where the list came from and one that says where its files are: the browser shows them, all but the publisher's name, in whose place the page has the copyright line (BL8), and a list that cannot be credited is not used. Where a list has a second licence address, it is an address. The notices are text in UTF-8, and so is each list. (Changed after the legal review: the notices, the copyright line, the place of the files and the second address are new here, and the rule used to be headed "Every list can be shown and is text". That a list without a copyright line or without the place of its files is not used is this document's judgement, and follows from BL8.)

**BC7. Never backwards.** A file with an earlier date than the lists in use does not replace them ([rule UV3 of own requests](own-requests.md#62-the-rules)).

**BC8. The blocker can be built from it, and its examples come out right.** At least one rule can be read. Every example of the table of contents gets the answer the file says, and there is at least one example of each answer (BF5).

**BC9. At a start, the newer of the two files that pass.** The browser holds two lists files: the one inside it ([rule UV6 of own requests](own-requests.md#62-the-rules)) and, once newer lists have been fetched, one in the profile. At a start each is checked, and the blocker reads the newer of those that pass. After an update of the browser that can be the one inside it. If neither passes, the blocker cannot start, and [the site button's rule SE6](ux/site-button.md#62-what-the-interface-needs-from-the-blocker) says what the person sees.

**BC10. A file that fails is not used, and nothing is sent because of it.** The blocker goes on with the lists it had, and a fetched file that fails is deleted. Nothing is sent to anyone because of the failure ([rule UC8 of own requests](own-requests.md#52-the-rules)), and the person is told only when no lists can be loaded at all (BC9) and, after 14 days in which the lists that the index names could not be put to use, by the line under the date of the lists ([rule EP7 of settings](ux/settings.md#52-privacy-and-protection), which took this up from follow-up 7). A file that fails BC1 or BC2 did not arrive as the index names it: that is a failed check in the sense of own requests, and it is tried again by its rule UW5. A file that passes both and fails a later check is the file the makers published, and fetching it again would bring the same bytes. For the timing of own requests that check has worked, since the host answered as the index says. The browser keeps the file's SHA-256 and does not fetch that file a second time; it fetches the next one that the index names. Own requests says that the lists file is fetched "if the index names a lists file other than the one the browser holds"; [section 7.4](#74-before-a-file-is-fetched) adds three cases to that, and [follow-up 13](#14-proposed-follow-ups) hands them over.

**BC11. Newer lists are put to use whole.** The blocker is built anew from the new file, beside the one that is answering, and takes its place when it is ready; the assumed library is made for that: "Making changes to the rules loaded is accomplished by creating a new engine to replace it."[17] Open pages are not reloaded, and their counts stay. Nothing is said; [section 10 of own requests](own-requests.md#10-what-the-person-sees) has it: "New lists are put to use without a word."

### 7.2 Files, worked

| # | The browser is handed | Used | Why |
| --- | --- | --- | --- |
| 1 | The lists file of the example, as the index names it | yes | Every check passed |
| 2 | The same, with an entry in its table of contents that this version does not know | yes | Every check passed |
| 3 | The file of the example, cut short by one byte | no | Its length is not the one the index names (BC1, UV5) |
| 4 | The same length, with one byte changed | no | Its SHA-256 is not the one the index names (BC2, UV5) |
| 5 | A file of 16 MiB and one byte | no | It is larger than a lists file may be (BC1) |
| 6 | The table of contents, the notices and the lists, not packed | no | It cannot be unpacked (BC3) |
| 7 | A small file that unpacks to more than 64 MiB | no | Unpacked, it is larger than lists may be (BC3) |
| 8 | A file that begins `blocker-lists 2` | no | It is in a form that this version does not know (BC4) |
| 9 | A packed file of some other kind | no | It does not begin as a lists file does (BC4) |
| 10 | A table of contents that is cut off in the middle | no | Its table of contents cannot be read (BC5) |
| 11 | A table of contents with 33 lists | no | Its table of contents names too few or too many things (BC5) |
| 12 | An example that names no page | no | Its table of contents cannot be read (BC5) |
| 13 | A table of contents that says 3 March where the index says 2 March | no | Its date is not the one the index names (BC5) |
| 14 | A table of contents whose lengths are one byte out | no | The lengths in its table of contents do not fit the file (BC5) |
| 15 | A list that is not the one its table of contents names | no | The list ublock-filters is not the one its table of contents names (BC5) |
| 16 | Something after the last list | no | The lengths in its table of contents do not fit the file (BC5) |
| 17 | A list with no licence in the table of contents | no | The list ublock-filters lacks something that has to be shown: its name, its publisher, its copyright line, its licence, where that licence is stated, where the list came from or where its files are (BC6) |
| 18 | A list that is not text | no | The list ublock-filters is not text (BC6) |
| 19 | The first list is not text, and the second is not the one the table of contents names | no | The list ublock-filters is not the one its table of contents names (BC5) |
| 20 | A good file of 2 March, while the blocker has lists of 9 March | no | It is older than the lists in use (BC7, UV3) |
| 21 | A file whose own example says that `https://example.org/style.css` is stopped | no | One of its own examples comes out wrong: https://example.org/style.css should be "stop" and is "let go" (BC8) |
| 22 | A file in which a new rule stops `https://example.org/style.css` | no | One of its own examples comes out wrong: https://example.org/style.css should be "let go" and is "stop" (BC8) |
| 23 | A file whose lists hold comments only | no | No rule in it could be read (BC8) |
| 24 | A file with no examples | no | It has no example of each answer (BC8) |
| 25 | A file as it was before the notices were added: its table of contents names none, and the lists follow it | no | Its table of contents names no notices (BC5) |
| 26 | A file whose notices have one word changed, at the same length | no | Its notices are not those that its table of contents names (BC5) |
| 27 | A file whose table of contents gives the notices one byte too many | no | Its notices are not those that its table of contents names (BC5) |
| 28 | Notices that are not text | no | Its notices are not text (BC6) |
| 29 | A list with no copyright line in the table of contents | no | The list ublock-filters lacks something that has to be shown: its name, its publisher, its copyright line, its licence, where that licence is stated, where the list came from or where its files are (BC6) |

The index of the example names a lists file of 2 March 2027; the values are made up. Row 2 is a file from a later year, which this version uses all the same (BF1). Rows 3 and 4 are files that did not arrive as the index names them. Row 20 is a good file that comes too late. Row 19 shows the order: the whole table of contents is checked (BC5) before any list is looked at (BC6). Every other row from 5 on is a file that the index does name, so a file that the makers' job built wrongly: the job's own checks ([section 8](#8-the-makers-job)) are there to stop these before they are published, and these checks are there for the day they do not. The model builds each file and puts it through the checks; it fails if a row stops at another check than the one the table names. (Changed after the legal review.) Rows 25 to 29 are new. Row 25 is a file in the form that this document had before the notices were added. Rows 26 and 27 are notices other than the ones the table of contents names. Row 28 is notices that cannot be shown, and row 29 a list that cannot be credited. Row 17 reads differently than it did, since a list now has more that must be shown.

### 7.3 At a start

| The state | The file in the profile | The file inside the browser | The blocker reads | Blocking |
| --- | --- | --- | --- | --- |
| A new profile | none | of 2027-03-02; passes | the file inside the browser, of 2027-03-02 | on |
| Lists of 9 March were fetched | of 2027-03-09; passes | of 2027-03-02; passes | the file in the profile, of 2027-03-09 | on |
| The browser was updated; the new version holds lists of 20 March | of 2027-03-09; passes | of 2027-03-20; passes | the file inside the browser, of 2027-03-20 | on |
| The file in the profile is damaged | of 2027-03-09; fails a check | of 2027-03-02; passes | the file inside the browser, of 2027-03-02 | on |
| The file inside the browser is damaged | of 2027-03-09; passes | of 2027-03-02; fails a check | the file in the profile, of 2027-03-09 | on |
| Both are damaged | of 2027-03-09; fails a check | of 2027-03-02; fails a check | none | not working: its lists could not be loaded (SE6) |
| A new profile, and the file inside the browser is damaged | none | of 2027-03-02; fails a check | none | not working: its lists could not be loaded (SE6) |

### 7.4 Before a file is fetched

| The index names | Fetched? | Why |
| --- | --- | --- |
| The file the browser holds | no | It is the file the browser holds |
| Another file, of 9 March | yes | It is another file than the one the browser holds, and not older |
| Another file of the same day | yes | It is another file than the one the browser holds, and not older |
| A file of 20 MiB | no | The index names it as larger than a lists file may be (BC1) |
| A file of 1 March | no | The index names it as older than the lists in use (BC7) |
| A file that arrived once as the index names it, and failed a later check | no | It arrived once as the index names it, and this version could not use it (BC10) |

The browser holds lists of 2 March 2027. Nothing here changes a request: each row decides only whether request O2 is made, from what the signed index says and from what the browser keeps ([section 13](#13-settings-this-specification-needs)).

## 8. The makers' job

### 8.1 The rules

**BJ1. One job, on the makers' machines, once a day.** It is the only thing that asks the lists' publishers for anything ([rule UV7 of own requests](own-requests.md#62-the-rules)). It is no part of the browser. Once a day is a judgement: the headers of EasyList and EasyPrivacy name four days as the time after which a copy is out of date, those of the uBlock Origin project's lists five or seven days, and that of its quick fixes twelve hours (read by `measure.mjs`, and kept in `measured.json`).

**BJ2. The job's table is a file in the repository.** It has one row for each list: its short name, its name, its publisher, the address it is fetched from, its licence, where that licence is stated, the licence line expected in its header, what stood at that address when it was read, as a SHA-256, the day those were last read, and whether the row is cleared, which means that BL5 is met for it. (Changed after the legal review.) A row has three fields more: the copyright line; a second licence address, where there is one; and the source address of the list, which is the place of the files it is built from. The makers' own list has a row as well. It is not fetched; the notices and the table of contents take its values from there. "Cleared" now means two things: the list's questions have written answers, which they have, and the things those answers ask for are built for it, which they are not (BL5). For the file that is published, the job fetches the rows that are cleared and no others. For test builds it builds a second file, from every row; that file is never put on the host or into a release (BL5). The table is changed by pull request, together with section 3.2 of this document (BL1).

**BJ3. Each list is fetched from its publisher's own address, over an encrypted connection.** At most once a day. The job says honestly what it is, with a name and an address of the project where its purpose can be read, as the roadmap asks of the browser. A list that cannot be fetched stays at its last good copy.

**BJ4. The header and the licence have to be the expected ones.** The list's title is the row's name, and its licence line is the row's. The job also fetches what stands at the address where the licence is stated, and compares it with what stood there when it was read (BL2); for all six lists the line in the header is only a link to that place (section 3.4). If any of the three differs, the list is held: it stays at its last good copy, and a person looks. A change there may mean a changed licence, and BL2 and BL3 then have to be gone through again before a newer copy is passed on.

**BJ5. A list that changed size out of all proportion is held.** One that lost more than half of its length since its last good copy, or more than doubled, is held. Both bounds are judgements.

**BJ6. The job tries its own requests before it publishes.** It builds a blocker from the lists, as the browser would, and puts a fixed set of requests to it. Some must be let go: for each of the sites in `docs/measurements/compatibility-target-sites.csv`, requests to the site's own name from its own pages. Some must be stopped: the made-up name of BF5. It does this three times. First with the last good copy of every list: if those answers are wrong, the set or the blocker has changed, nothing is published, and a person looks. Then with today's copy of one list at a time, among the last good copies of the others: a list whose new copy makes an answer wrong is held. Last with everything that is left: if an answer is wrong only now, two new copies do not go together, nothing is published, and a person looks. The set is a file in the repository and is changed by pull request. It is tried with the blocker of the newest release and with that of the oldest version that is still supported (BF1).

**BJ7. A held list is somebody's task.** The job tells the makers each day which lists are held and why. After 14 days a held list is a person's decision: mend the row, or take the list out of the table by pull request. The 14 days are a judgement.

**BJ8. The file is built as section 6 says, and published only when it has changed.** The lists go in in the order of the table, unchanged (BF3). (Changed after the legal review.) The job writes the notices from its table and fixed words. The words are a file in the repository and are changed by pull request, like the table; the values come from the rows of the lists that are in the file. The licence text is a file in the repository too. The job adds it to the notices only if its SHA-256 is the expected one, which is kept beside the fixed words, and it never shortens the text, wraps its lines anew or translates it. The address to which questions about the lists go is a value kept with the fixed words, since no row of the table holds it. If the text is not the expected one, if a row lacks a value that the notices name, or if the fixed words have no paragraph for a list's publisher, the job publishes nothing, and a person looks. The same lists and the same rows give the same file, byte for byte: the time given for a list is the time at which that copy of it was first fetched, and the packing writes no time and no file name into its header. A new file is published when a list has changed, or what the table of contents shows of a list, or the notices (changed after the legal review), or the examples; it gets the day's date. The job hands the file, its length, its SHA-256 and its date to whoever signs the index. The job holds no key that signs anything (#221).

**BJ9. Every published file is kept, for a stated time.** The makers keep each lists file they have published, so that the lists can be had exactly as they were passed on. (Changed after the legal review.) Each published file is kept while it or a release holding it is offered, and three years after. The job's record is kept for ten years. The record is what the job wrote down of a run: its day, which copy of each list went into the file, by its SHA-256, the table of contents it wrote, what it found at the address where each licence is stated (BJ4), and the state of the repositories (BJ11). Both times are the legal review's and not judgements of this document; [section 8.4](#84-what-is-kept-worked) works them. This used to end "For how long is part of question 9."

**BJ10. Every build contains the newest published file.** [Rule UV6 of own requests](own-requests.md#62-the-rules) puts a lists file into every build. (Changed after the legal review.) The lists file is a file of its own in the package, beside the program. It is never built into the program, and no compiled copy of the lists is in the package (BF6). "The file inside the browser" means that file, wherever this document says it. It is the newest that the job has published when the build is made, and its SHA-256 is written down with the build, in the component list that the roadmap asks for. This matters more since the updating of the lists may be off in a new profile ([rule UO2 of own requests](own-requests.md#91-the-rules)): for a person who never turns it on, the lists inside the browser are the lists.

**BJ11. The job writes down what a copy was built from, and keeps the publishers' repositories.** (Changed after the legal review: a new rule.) For each copy of a uBlock Origin list that it takes, the job records the state of the project's repository at that moment: the newest commit of `uBlockOrigin/uAssets` when the copy was fetched. A copy for which that state cannot be read is held, and the list stays at its last good copy; that it is held is a judgement. The job also keeps up-to-date copies of that repository and of EasyList's, `easylist/easylist`, and updates both with every run. If a copy of a repository cannot be brought up to date, the makers are told with the day's report (BJ7), and no list is held for it. These requests are the job's like the others: over an encrypted connection, at most once a day for each repository, and under the job's own name (BJ3).

### 8.2 The job's table

One row, as an example. The values are those of 11 December 2026.

| Field | Value |
| --- | --- |
| Short name | `easylist` |
| Name | EasyList |
| Publisher | The EasyList authors (https://easylist.to/) |
| Fetched from | `https://easylist.to/easylist/easylist.txt` |
| Licence | as section 3.2 has it; where a publisher leaves a choice, with the words "at your choice", since the page of licences shows it to the person as it stands (section 6.2) |
| Stated at | `https://easylist.to/pages/licence.html` |
| Copyright line (changed after the legal review: this row and the next two are new) | Copyright (c) The EasyList authors (https://easylist.to/) |
| A second licence's address | `https://creativecommons.org/licenses/by-sa/3.0/` |
| The files it is built from | `https://github.com/easylist/easylist` |
| Licence line expected in the header | `https://easylist.to/pages/licence.html` |
| What stood at that address | the SHA-256 of the page as it was read on that day |
| Last read | 11 December 2026 |
| Cleared | no: its questions have written answers, and the things those answers ask for are not built (changed after the legal review: this used to read "no: questions 1, 2, 3, 4 and 9 are open") |

### 8.3 The job, worked

| # | The run | EasyList | EasyPrivacy | uBlock filters | A new lists file? |
| --- | --- | --- | --- | --- | --- |
| 1 | Every list came, and two have changed | today's | today's | today's | yes: a new lists file, for the index (BJ8) |
| 2 | Every list came, and none has changed | today's | today's | today's | no: nothing changed (BJ8) |
| 3 | EasyPrivacy could not be fetched; EasyList has changed | today's | the last good copy: it could not be fetched (BJ3) | today's | yes: a new lists file, for the index (BJ8) |
| 4 | A changed uBlock filters came from an address that begins `http:` | today's | today's | the last good copy: it did not come over an encrypted connection (BJ3) | no: nothing changed (BJ8) |
| 5 | The header of a changed uBlock filters names another licence | today's | today's | the last good copy: the licence line in its header has changed (BJ4) | no: nothing changed (BJ8) |
| 6 | The licence file of the uBlock Origin project is no longer the one that was read | today's | today's | the last good copy: what stands at the address where its licence is stated has changed (BJ4) | no: nothing changed (BJ8) |
| 7 | The header of a changed EasyPrivacy says "Title: EasyList" | today's | the last good copy: its header names another list (BJ4) | today's | no: nothing changed (BJ8) |
| 8 | EasyList came with 40 rules where its last good copy has 100 | the last good copy: it has lost more than half of its length since its last good copy (BJ5) | today's | today's | no: nothing changed (BJ8) |
| 9 | EasyList came three times as long as its last good copy | the last good copy: it has more than doubled since its last good copy (BJ5) | today's | today's | no: nothing changed (BJ8) |
| 10 | A new rule of EasyList stops `https://example.org/style.css`, which the job expects to be let go; EasyPrivacy has changed | the last good copy: with it, the job's own requests come out wrong (BJ6) | today's | today's | yes: a new lists file, for the index (BJ8) |
| 11 | EasyList and EasyPrivacy each came with such a rule; uBlock filters has changed | the last good copy: with it, the job's own requests come out wrong (BJ6) | the last good copy: with it, the job's own requests come out wrong (BJ6) | today's | yes: a new lists file, for the index (BJ8) |
| 12 | The job's requests have gained `https://example.org/style.css`, which the last good copy of EasyList stops as well; EasyPrivacy has changed | today's | today's | today's | no: the last good copies themselves give wrong answers: the job's requests or the blocker have changed, and a person looks (BJ6) |
| 13 | The row of EasyPrivacy is not cleared | today's | not fetched: its row is not cleared (BJ2) | today's | yes: a new lists file, for the index (BJ8) |
| 14 | No list has changed; the name of EasyList's licence in its row was corrected by pull request | today's | today's | today's | yes: a new lists file, for the index (BJ8) |
| 15 | No row is cleared | not fetched: its row is not cleared (BJ2) | not fetched: its row is not cleared (BJ2) | not fetched: its row is not cleared (BJ2) | no: there is no list to put in a file |
| 16 | The run for test builds, with no row cleared | today's | today's | today's | yes: a file for test builds, which goes to no host and into no release (BJ2) |
| 17 | No list has changed; the licence text that the job holds has lost its last line | today's | today's | today's | no: the notices cannot be written: the licence text that the job holds is not the expected one, and a person looks (BJ8) |
| 18 | A changed uBlock filters came, and the state of the project's repository could not be read | today's | today's | the last good copy: the state of its publisher's repository at that moment could not be read (BJ11) | no: nothing changed (BJ8) |
| 19 | No list has changed; the copyright line of EasyList in its row was corrected by pull request | today's | today's | today's | yes: a new lists file, for the index (BJ8) |
| 20 | EasyPrivacy has changed; the row of EasyList has lost its copyright line | today's | today's | today's | no: the notices cannot be written: the row of easylist lacks something that the notices name, and a person looks (BJ8) |
| 21 | Every list came, and two have changed; the job's copy of the EasyList repository could not be brought up to date | today's | today's | today's | yes: a new lists file, for the index (BJ8). The makers are told: the copy of the repository easylist/easylist could not be brought up to date (BJ11) |

A list in its thirteenth day of being held is "held for 13 days: the makers are told (BJ7)"; on the fourteenth it is "held for 14 days: a person decides whether to mend the row or to take the list out (BJ7)".

The last file that was published holds a good copy of each of three lists; the lists are made up, and the job is shown with three so that the table can be read. In rows 4 to 9 the one list that changed is held, so the file would be the same as the last one and none is published. In rows 10 and 11 another list has changed as well, so a new file goes out with the last good copies of the held lists in it. In row 12 no copy of EasyList gives the right answers, so nothing is published. Row 14 is a file that differs from the last one only in its table of contents. Row 15 is today (BL5), and row 16 is the second file of BJ2. (Changed after the legal review.) Rows 17 to 21 are new. In rows 17 and 20 the notices cannot be written, so nothing is published although the lists themselves are in order. In row 18 the new copy of uBlock filters is held because the state of the project's repository could not be read (BJ11). Row 19 is a file that differs from the last one only in its notices and its table of contents. In row 21 a file is published all the same, and the makers are told about the repository.

### 8.4 What is kept, worked

(Changed after the legal review: this section is new.)

| What | Kept |
| --- | --- |
| A lists file that was on the host until 9 March 2027, and inside no release | until 2030-03-09: three years after it was last offered (BJ9) |
| A lists file that was on the host until 9 March 2027, and inside a release that was offered until 1 June 2028 | until 2031-06-01: three years after it was last offered (BJ9) |
| A lists file that left the host on 9 March 2027, and is inside a release that is still offered | for as long as it is offered, and three years after (BJ9) |
| The lists file that is on the host today | for as long as it is offered, and three years after (BJ9) |
| A lists file that was inside two releases, offered until 1 June 2028 and until 29 February 2028 | until 2031-06-01: three years after it was last offered (BJ9) |
| A lists file that was last offered on 29 February 2028 | until 2031-03-01: three years after it was last offered (BJ9) |
| The job's record of its run of 2 March 2027 | until 2037-03-02: ten years (BJ9) |

The days are made up. A lists file is offered while the host serves it, and while a release that holds it can still be had from the makers; the three years are counted from the last such day. What "offered" covers is this document's reading of BJ9, and a judgement. The model fails if a file that is still offered somewhere may be thrown away.

## 9. What the blocker is asked

### 9.1 The rules

**BQ1. While blocking is on for the site, every request that a page causes is asked about before it goes out, the tab's own document apart.** That is [the site button's rule SE1](ux/site-button.md#62-what-the-interface-needs-from-the-blocker), with the two limits that its specification already sets: where blocking is off, for the site or for every site, the blocker is not asked (its rule SE4), and the tab's own document is never stopped (BQ5). It holds from the first moment: a request that a page causes while the lists are still being read at a start waits until the blocker can answer, or until it is known that it cannot start (BC9). A tab that is restored at a start is not a way round the blocker.

**BQ2. The engine's additions are asked about too.** A page causes requests that neither the person nor a script of the page asked for at that moment; [section 3.5 of own requests](own-requests.md#35-requests-the-engine-adds-while-it-loads-a-page) lists eight kinds. Within BQ1, none of them goes out unasked. One that has an address of its own gets a question of its own. One that only prepares another request, the preflight, goes by the answer to that request. [Section 9.2](#92-the-requests-the-engine-adds) has a row for each.

**BQ3. A request made by reading ahead is stopped, and is counted when the page asks for itself.** The engine reads ahead in a page and fetches what the page will need. If the blocker stops such a request, nothing is fetched, and the stop adds to no number: when the page comes to the place, it asks for the file itself, the blocker is asked again, and that stop is the one the site button counts. Counting both would show two blocked requests for every blocked script that stands in a page's text, although the page names the address once. Where a page itself names an address twice, as with a file that it marks `preload` and then uses, both attempts are the page's, and both count (row 6 of section 9.4).

**BQ4. A preflight goes by the answer to its request.** Before some requests of a script to another site, the engine first asks that site whether the request is allowed. The blocker is asked about the script's request before anything is sent. If the answer is "stop", there is no preflight. If it is "let go", the preflight and then the request go out.

**BQ5. The tab's own document is never stopped.** The address that the person typed or clicked is loaded, and so is one that a page sends its tab to; the site button's specification assumes that the tab's own document is not blocked, and this document keeps to it. That is why a list of dangerous sites is not taken (BL4): it works by stopping the document. What the browser does about a dangerous site is for #77 and for the day the roadmap places that protection. Only that document is let go without a question: one that a frame goes on to, by a link or by its own script, is a request like the first one of the frame, and the blocker is asked about it as a frame (since #717; before, the engine's word for both was the same, and neither was asked about).

**BQ6. A background refresh is asked about, and a stop of it is not counted.** When the engine uses a kept copy of a file and fetches a fresh one in the background, the fresh one is a request like the first, and the blocker is asked about it. A stop there can happen when newer lists have been put to use since the page asked. It adds to no number: the page asked once, and was answered.

**BQ7. A stop is never reported to a site.** The reports that a page may ask for are requests, and the blocker is asked about each (section 9.2). And a stop by the blocker is not itself something to report: no report goes to any address because the blocker stopped a request.

**BQ8. For a stopped request, nothing goes out.** No connection, no lookup of the host's name, no preflight and no part of the request. That is what [the site button's rule SN1](ux/site-button.md#61-the-rules) means by "before anything was sent to the network", and [BT3](#10-tests) watches for it from outside. *A frame whose address is stopped keeps the document it had, an empty one if it is new, and the page around it finishes loading and gets its `load` event (issue #853, `preck/shell/tests/blocker_page.rs`). The frame's element gets no `load` event of its own. By Mozilla's bug 1418975, read on 23 December 2026 and not tried here, Firefox does the same when an extension stops a frame, and Chrome shows an error page in the frame and does fire that event.*

**BQ9. A call's server is asked about by its host.** A page that sets up a call between two browsers names servers that the engine then contacts. Their addresses do not begin with `http`. The assumed library answers only for addresses that begin with `http`, `https`, `ws` or `wss` (`is_supported` in its `request.rs`),[21] and the ten lists that were counted hold no rule for such connections (section 3.4). So the blocker is asked about `https://` followed by the server's host, as a request for "something else": a host that the lists stop outright is then not contacted for a call either. That is a judgement, and it is looked at again when calls are built, in phase 5 of the roadmap; the feature is off in the engine today.

**BQ10. A service worker's requests between visits are asked about with the worker's own site as the page.** The switch that turns blocking off for a site ([the site button's rule SE4](ux/site-button.md#62-what-the-interface-needs-from-the-blocker)) holds for that site's worker as well. A stop is counted in no tab and in the total, as the site button's rules SN4 and SN7 already say. The feature is off in the engine today.

**BQ11. Two more words for what a request is for.** The site button's rule SE1 lists what a request can be for: a script, an image, a frame, a style sheet, a font, media, a message sent in the background, a connection kept open. The table of section 9.2 needs two more: "a report", and "something else". They were proposed to that specification. *Its rule SE1 now has them ([follow-up 2](#14-proposed-follow-ups)).*

**BQ12. A request that the engine has already refused is not the blocker's.** The engine refuses some requests by itself: those that break the page's own security policy, and unencrypted parts of an encrypted page. [The site button's rule SN2](ux/site-button.md#61-the-rules) says that these are not counted. The blocker is not asked about them, or its answer is not counted; [section 11](#11-what-this-needs-from-the-engine-and-the-window) says what the engine does today.

### 9.2 The requests the engine adds

The rows are those of section 3.5 of own requests, in its order; the model reads that section and fails if the two tables do not have the same rows. "The engine today" is what the code shows, read and not run ([section 11](#11-what-this-needs-from-the-engine-and-the-window)).

| What the engine asks for | Is the blocker asked? | As | With which page | If the answer is "stop" | Does a stop count on the site button? | The engine today |
| --- | --- | --- | --- | --- | --- | --- |
| `/favicon.ico`, when a page names no icon of its own | yes, a question of its own | an image | the page the icon is for | No icon is fetched; the tab shows the icon of a page without one | yes, on the page | Asked: `maybe_fetch_fallback_favicon` makes an ordinary request for an image |
| A file that a page will need, found by reading ahead in the page | yes, a question of its own | what the file is for: a script, an image, a style sheet | the page that is being read | Nothing is fetched ahead. When the page comes to ask for the file itself, the blocker is asked again | no; the page's own request for the file is | Asked, but the window cannot tell such a request from the page's own: the mark is the channel `FetchChannels::Prefetch`, which `WebResourceRequest` does not carry |
| What a page marks as `prefetch`, `preload` or `modulepreload` | yes, a question of its own | what the mark says the file is for; for `prefetch`, "something else" | the page that marks it | Nothing is fetched. If the page later uses the file, that is a request of its own, and is asked about again | yes, on the page | Asked: each is an ordinary request |
| A question to another site before a script's request to it (a "preflight") | with the request it belongs to: one question for both | the script's request, about which the blocker is asked first | the page whose script asks | If the script's request is stopped, no preflight is made. A preflight is never stopped alone | no | So by reading: `main_fetch` asks the window before `http_fetch` makes the preflight, and `cors_preflight_fetch` does not ask again |
| A report that a page broke the security policy it set for itself, or another report a page has asked for | yes, a question of its own | a report | the page whose policy names the address | The report is not sent, and nobody is told. A stop by the blocker is itself never reported (BQ7) | yes, on the page | Asked: both are ordinary requests, marked `Destination::Report` |
| A fresh copy of a file the browser has kept, fetched in the background | yes, a question of its own | what the kept file was asked for as | the page that used the kept copy | No fresh copy is fetched; the kept one is used until it runs out | no | Asked again, through `fetch`, by `spawn_stale_while_revalidate`; the window cannot tell it from the page's own request |
| The computer's public address, for a call between two browsers | yes, a question of its own | "something else", about the server's host | the page that sets up the call | The server is not contacted. Whether the call still works is the page's matter | yes, on the page | Not asked: the feature is off (`dom_webrtc_enabled`), and such a connection is not made through `main_fetch` |
| What a service worker of a site fetches between visits | yes, a question of its own | what the worker asks for it as | the worker's own site | Nothing is sent; the worker is told the request failed | in no tab; in the total of all tabs (SN4, SN7) | Not made today: `dom_serviceworker_enabled` is off. `ServoDelegate::load_web_resource` is the place for requests that belong to no page |

*Since issue #249 the window is told which request is the engine's reading ahead and which a background refresh (`is_reading_ahead` and `is_background_refresh` of `WebResourceRequest`), so it can now tell both from a page's own request. The last column stands as the engine was read for this document, before that change ([follow-up 3](#14-proposed-follow-ups)).*

### 9.3 Other requests

Not new rules: each is settled by the document named, and stands here so that the list is whole.

| Request | Is the blocker asked? | Settled in |
| --- | --- | --- |
| The tab's own document | no | The site button, the assumptions under its rule SE6: the tab's own document is not blocked (BQ5) |
| A redirect of a request that was let go | yes | The site button, rule SN6. By reading, the window is asked again and is handed the first address, not the one the redirect points to (section 11) |
| A connection kept open (WebSocket) | yes | The site button, rule SE1. By reading, such a connection goes through `main_fetch` with its address turned into one that begins `http`, and the window is not told that it is one |
| The three requests of the browser's own | no | Own requests, rule UR2: they do not use the engine's loading of pages |
| A search, and suggestions while typing | no | They are the tab's own document, or the window's request; the address field, sections 5.5 and 6 |
| The lookup of a host's name, and the system's checking of a certificate | no | Own requests, section 3.6. Neither is made for a request that the blocker stopped (BQ8) |

*Since issue #249 the window is handed the address that a redirect points to (`redirect_url`) and is told that a request opens a connection kept open (`keeps_connection_open`). The two rows that say otherwise stand as the engine was read before that change ([follow-up 3](#14-proposed-follow-ups)).*

#### Requests that name no tab, and tabs that have been closed

Added with issue #787. Beacons, policy reports and the pictures of notifications named no tab, and the window asked the blocker only about requests of a tab, so they went out unasked. They name their page's tab now, and are asked about and counted like any other request. A request whose tab has been closed (a beacon or a request of a shared worker that is still on the way) reaches the window through `ServoDelegate::load_web_resource`, and is asked about there, with the same switch for the site; no page is open for which a stop would be counted. Its page is the referrer, else what its document knew of the tab's page. A frame of another site and a sandboxed frame know nothing of it, so the window remembers the address that each closed tab showed last: in memory only, for the last 32 closed tabs and for ten minutes or until the history is cleared or their page or site is deleted from it, and those of private windows until the last private window is closed. A request for which no page is known is judged as another site's, so that a rule `$third-party` stops it. A dedicated or shared worker names the page that it was started for (`page_url`); a shared worker that several tabs use goes on naming the first one's. A `fetch` with `keepalive` is asked about like any other request of its tab, also after the tab has gone ([below](#requests-that-go-on-without-their-page)).

#### Requests that go on without their page

Added with issue #876. A request with `keepalive` (`fetch()`, `Request`, `navigator.sendBeacon`, `fetchLater`) is not ended when its page is left or its tab is closed. A page uses it to save something at the last moment.

- **Bytes under way.** The Fetch Standard's limit holds: the bodies of the `keepalive` requests of one page (its fetch group, with the dedicated workers that count for the same page) may be 64 KiB together while they are under way. A request that goes over it fails. `sendBeacon` also counts the bodies of those that still wait for their turn, and returns `false` for one that does not fit.
- **Time without the page: 30 seconds** (the setting `network_keepalive_time_after_page_ms`). The clock starts when the page is gone, not when it is only left and kept in the tab's history. Then the request is ended, whether the server has not answered yet or is still sending. 30 seconds is long enough for a slow connection to deliver 64 KiB, and short enough that a closed page does not stay in contact with a server. A request of a shared or service worker that counts for a page that has gone gets the same 30 seconds.
- **The blocker** is asked about it as above, with the page's address as its source. Redirects after the tab has gone are asked about too.
- **Private windows.** The requests of a private page end with the private session, which ends when the last private view is closed ([#606](https://github.com/Preckster/project-sisu/issues/606)): every request of the session is cancelled at once, `keepalive` ones too, and what a page of it still sends is cancelled before it starts. Until then a closed private tab is like any other tab, and its requests get the 30 seconds. Not built: when one private window closes while another stays open, its requests are to end at once too.

With the process split there is one exception to "no page is open for which a stop would be counted". A shared worker goes on naming the tab of the page that made it. When that tab has been closed for 10 seconds, the worker's requests go on for the tab of another page that uses the worker, if there is one ([process broker, check 42](process-broker/717-tab-of-a-request.md)), and what the blocker stops there is counted for that tab.

These stay outside the blocker, and these only:

| Request | Why |
| --- | --- |
| The tab's own document | BQ5 |
| A request that the engine has already refused | BQ12: nothing is sent |
| A preflight | BQ4: it goes by the answer to its request |
| The window's own download, and going on with one (`NetworkManager::fetch_download`, marked `is_own_download`) | The person asked for the file, no page causes the request, and the first request for it was the tab's own document (BQ5) |
| The browser's own requests, such as the update of the lists | [Own requests, rule UR2](own-requests.md#4-the-rules-about-the-list): they do not use the engine's loading of pages |
| The lookup of a host's name, and the system's checking of a certificate | Own requests, section 3.6; neither is made for a stopped request (BQ8) |
| A call's server | BQ9: the feature is off, and its connection does not pass `main_fetch`; to be built with calls |

### 9.4 Worked

| # | What happens | Times the blocker is asked | Requests that go out | Blocked on this page | Added to the total of all tabs |
| --- | --- | --- | --- | --- | --- |
| 1 | A script in the page's text, which the lists stop: read ahead, then asked for by the page | 2 | 0 | 1 | 1 |
| 2 | The same script, which the lists let go | 2 | 1 | 0 | 0 |
| 3 | A script's request to another site that needs a preflight, let go | 1 | 2 | 0 | 0 |
| 4 | The same request, stopped | 1 | 0 | 1 | 1 |
| 5 | `/favicon.ico` of a site whose icon the lists stop | 1 | 0 | 1 | 1 |
| 6 | A file marked `preload` and then used by the page; the lists stop it | 2 | 0 | 2 | 2 |
| 7 | A report to an address that the lists stop | 1 | 0 | 1 | 1 |
| 8 | A kept copy is used and refreshed in the background; the lists let it go | 2 | 1 | 0 | 0 |
| 9 | The same, and newer lists that stop the address were put to use in between | 2 | 0 | 0 | 0 |
| 10 | A request that was let go is redirected to an address the lists stop | 2 | 1 | 1 | 1 |
| 11 | A service worker asks for a stopped address between visits | 1 | 0 | 0 | 1 |
| 12 | A call's server on a host that the lists stop outright | 1 | 0 | 1 | 1 |
| 13 | A page sends its tab to an address on a host that the lists stop outright | 0 | 1 | 0 | 0 |
| 14 | Blocking is off for the site: a file read ahead, a report, and a script's request with its preflight | 0 | 4 | 0 | 0 |

The last two columns are worked out by the site button's own model, from the stops that this model hands it; so the two documents count in one way. In row 1 the blocker is asked twice and one request is counted (BQ3). In row 3 one question lets two requests go, the preflight and the script's own (BQ4). In row 6 the page names the file twice, once in the mark and once where it uses it, and [the site button's rule SN5](ux/site-button.md#61-the-rules) counts every attempt. In row 9 the refresh is stopped and nothing is counted (BQ6). In rows 2 and 8 the page's own request is asked about and sends nothing, because it is answered from what the engine already holds. Row 10 is what the site button's rule SN6 asks for; the engine could not do it when this was written (section 11). *Since issue #249 it hands the window the address that is needed.* In row 13 the blocker is not asked about the tab's own document, which is loaded (BQ5). In row 14 blocking is off for the site, so the blocker is not asked at all, and four requests go out: the file that was read ahead, the report, the preflight and its request.

## 10. Tests

None of these can be run today: there is no blocker. Until there is, the model stands in for the first. A second script in the model's folder breaks the model on purpose, once for each of 227 faults, and each is noticed: by a check of the model or, for a few, because the broken model stops with an error (the model's README has the numbers). (Changed after the legal review: there were 75. The others break the notices, the checks of a file that concern them, what the job writes and keeps, what a release may hold, the page of licences and the checks of a release.)

**BT1. The tables of this document as unit tests.** The questions of section 5.3, the files of section 7.2, the starts of section 7.3 and the rows of section 9.4, each against the code that does the thing.

**BT2. The real lists.** A test build reads the lists file that the job built that day. Every example of the file comes out right. The test writes down how many rules were read, how many were skipped as not used and how many as not readable, for each list, so that a jump from one day to the next is seen. A list with a rule under a condition that does not hold is read, and the rule is shown not to be in use (BK4).

**BT3. Watched from outside.** With the watcher that tests UT2 and UT7 of own requests use: a local test page causes each of the eight kinds of request of section 9.2 that the engine can make, once towards a host that the lists stop and once towards one that they let go. Towards the first there is no connection and no lookup of its name (BQ8). Towards the second the request arrives. The number on the site button is the one that section 9.4 gives.

**BT4. A file that fails.** The stand-in host of own requests serves each file of section 7.2 in turn. The blocker goes on with the lists it had; the host receives nothing because of the failure; and a file that passed BC2 and failed later is not asked for a second time (BC10).

**BT5. The first moment.** A test build in which reading the lists is made slow: a page that is restored at the start sends nothing towards a stopped host, however long the lists take (BQ1).

**BT6. The job.** The rows of section 8.3 as tests of the job. The same lists give the same file twice (BJ8). A list whose licence line has changed is held (BJ4). (Changed after the legal review.) The notices of a run have a paragraph for each list in the file and for no other, and end with the licence text; a licence text with one byte changed stops the run (BJ8). The record of a run names the state of the repository for each copy of a uBlock Origin list (BJ11).

**BT7. Release checks.** Of a release build only: the lists file inside it holds no list whose row is not cleared (BL5); every list in it has its lines on the page of licences and notices (BL8); the file's SHA-256 is in the build's component list (BJ10); and the file passes every check of section 7. The file that the job builds for test builds fails the first of these, which is what keeps it out of a release (BJ2). (Changed after the legal review.) The release check also finds: the lists file as its own file in the package, with no copy of the lists inside the program's file and no compiled copy beside it (BJ10, BF6); the notices in the lists file, with a paragraph for every list in it and the licence text at their end; the licence text among the package's licence texts, with the expected SHA-256; the package's licence field naming the lists' licences, where the format has one; and no PLACEHOLDER left in the notices or in the table of contents. [Section 10.1](#101-the-checks-of-a-release-worked) works thirteen packages.

**BT8. An old version and a new file.** The oldest version of the browser that is still supported reads the lists file of the day (BF1).

### 10.1 The checks of a release, worked

(Changed after the legal review: this section is new.) Thirteen packages put to the model's release check, which is test BT7 as far as the lists go.

| # | The package | May it go out? | Why |
| --- | --- | --- | --- |
| 1 | A release as it should be | yes | Every check passed |
| 2 | The lists are built into the program, and the package has no lists file | no | The lists file is not in the package as one file of its own (BJ10) |
| 3 | The lists file is a file of its own, and the program holds a copy of EasyList as well | no | The lists are built into the program (BJ10) |
| 4 | Beside the lists file lies a compiled copy of the lists | no | A compiled copy of the lists is in the package (BF6) |
| 5 | The lists file is one from before the notices were added | no | The lists file fails a check of section 7: its table of contents names no notices (BC5) |
| 6 | The notices in the lists file stop before the licence text | no | The notices in the lists file do not end with the licence text (BF2) |
| 7 | The licence text among the package's licence texts has one byte changed | no | The licence text is not among the package's licence texts with the expected SHA-256 (BT7) |
| 8 | The package's licence field says `MPL-2.0` and nothing else | no | The package's licence field does not name the licence of the list easylist (BT7); The package's licence field does not name the licence of the list ublock-filters (BT7) |
| 9 | A package of a kind that has no licence field | yes | Every check passed |
| 10 | A lists file in which PLACEHOLDER still stands where the makers' name belongs | no | A PLACEHOLDER is left in the notices or in the table of contents (BT7) |
| 11 | The lists file that the job built for test builds: the row of uBlock filters is not cleared | no | The list ublock-filters is in the file although its row is not cleared (BL5) |
| 12 | The SHA-256 of the lists file is not in the component list | no | The SHA-256 of the lists file is not in the component list (BJ10) |
| 13 | The notices in the lists file have no paragraph for uBlock filters | no | The notices have no paragraph for the list ublock-filters (BJ8) |

The package, its files and its values are made up, and the licence text is the model's stand-in. Row 9 passes because a package of that kind has no field to name a licence in; the notices name the licences all the same. In row 8 the field names the licence of the program and of the makers' own list, and not those of the two other lists. For the six lists, the lists add `GPL-3.0-only AND (GPL-3.0-or-later OR CC-BY-SA-3.0)` to whatever the field says for the program; what it says for the program is for #173 and #179. The identifiers are this document's reading of the licences as section 3.2 names them, written so that the check can be worked. Which identifiers the field has to hold for the lists is settled with the field itself, under #173, and BT7 then checks for those. Row 10 is the lists file of section 6.2, which still says PLACEHOLDER. Row 11 is the file that the job builds for test builds, which BL5 keeps out of a release. How a real check tells that a program's file holds a list is for whoever builds the check: the model looks in the program's file for the bytes of the lists file and of each list.

## 11. What this needs from the engine and the window

The code was read on `dev` at commit `b13e58d922`, on 11 December 2026. The files named here were compared again at `8585112f8e` on the same day: one had changed, `prefetch.rs`, and still sends what it reads ahead through `FetchChannels::Prefetch`. It was read, not run, and only the files named were looked at. **Since then** issue #249 has landed on `dev` (`cabf1b7`): `WebResourceRequest` carries `is_reading_ahead`, `is_background_refresh`, `keeps_connection_open`, `redirect_url` and `is_already_refused`, which are the fields that the second, fourth, fifth and sixth rows below say are missing; the blocker's hook (issue #248, `preck/blocker/src/hook.rs`) uses them. The table is left as it was written.

| Needed for | What was found | What is missing |
| --- | --- | --- |
| BQ1, BQ2: every request is asked about, and before a kept copy is used | `main_fetch` in `components/net/fetch/methods.rs` calls `RequestInterceptor::intercept_request` (`components/net/request_interceptor.rs`) for every request that passes through it, before it hands the request on by its scheme; the kept copies are read later, by `http_network_or_cache_fetch` and what it calls (`components/net/http_loader.rs`). That answers, by reading, what section 12 of the site button left open | Seeing it run (BT3). Whether it can be answered quickly enough for every request is still not established |
| BQ3, BQ6: telling the engine's reading ahead and its background refresh from a page's own request | The window is given the request's method, address, header fields, `destination`, `referrer_url`, `is_for_main_frame` and `is_redirect` (`WebResourceRequest` in `components/shared/embedder/lib.rs`). Reading ahead is marked by the channel `FetchChannels::Prefetch` (`components/script/dom/servoparser/prefetch.rs`, `components/net/resource_thread.rs`), and a refresh is made by `spawn_stale_while_revalidate` in `http_loader.rs`; neither mark reaches the window | A field that says so. Without it both are stopped correctly and counted wrongly |
| BQ4: no preflight for a stopped request | `http_fetch` makes the preflight with `cors_preflight_fetch`, after `main_fetch` has asked the window; the preflight goes to `http_network_or_cache_fetch` and is not asked about again | Nothing, by reading |
| BQ12: a request the engine refused is not counted | `main_fetch` sets a refused answer for a request that breaks the page's policy, uses a bad port or is an unencrypted part of an encrypted page, and calls `intercept_request` all the same | Either the window is not asked about a request that is already refused, or it is told |
| The site button's rule SN6: a redirect is asked about | `http_redirect_fetch` in `http_loader.rs` adds the new address to the request and calls `main_fetch` again, and `is_redirect` says so. But the window is handed `request.url()`, which is the first address of the request, and not `current_url()`, which is the one the redirect points to (`components/shared/net/request.rs`) | The address that the redirect points to. Without it the blocker is asked about the first address a second time, and rule SN6 cannot be carried out |
| The site button's rule SE1: a connection kept open | `websocket_connect` in `components/net/resource_thread.rs` goes through `fetch`; a comment in `methods.rs` says that for such a connection "the URL scheme is converted to http(s)" | A field that says the request opens such a connection; its `destination` does not |
| The page that a request belongs to | `referrer_url` is the address after the page's referrer policy has been applied, and can be empty. The window is told which tab the request belongs to | Which document of the tab, where a tab holds an old and a new one for a moment ([the site button's rule SN3](ux/site-button.md#61-the-rules)). *Since issue #389 the window is given `page_url`: the address of the tab's page as the document that made the request knows it (`RequestClient::top_level_url`). The tab's own address, which the window is told after the move, still names the previous page for a moment after a load starts, and a request of the new page that is asked about then used to be judged against the old page (the page test failed at random for it). The blocker's question and the site button's switch now use `page_url`, and the tab's address only for a request that no document made.* |
| BQ9: a call's server | The feature is off: `dom_webrtc_enabled` is false in `components/config/prefs.rs`. The servers are handed on by `components/script/dom/webrtc/rtcpeerconnection.rs` to the media code (`configure` in `components/media/webrtc/`, as section 3.5 of own requests has it), not through `main_fetch` | A question to the window before a server is contacted, when calls are built |
| BQ10: a service worker between visits | The feature is off: `dom_serviceworker_enabled` is false. `ServoDelegate::load_web_resource` in `components/servo/servo_delegate.rs` is, by its comment, for loads that belong to no view; the comment on the method of the same name in `webview_delegate.rs` gives service workers as the example | The worker's site in what the window is given |
| BQ1: waiting at a start | Not looked for | A way to hold a page's requests until the blocker can answer |
| BK, BF, BC: the blocker and the file | No blocker is in the tree: `Cargo.lock` does not mention `adblock`. It does hold `flate2`, `sha2` and `serde_json`, which unpack gzip, work out a SHA-256 and read JSON | The blocker; the reading of conditions (BK4); the checks of section 7 |
| BJ: the job | Nothing | The job, its table, its set of requests, and a machine to run it on |

*Since issue #249 the engine hands the window what four rows of this table ask for in their last column: a mark for reading ahead and one for a background refresh (BQ3, BQ6), a mark for a request that the engine has already refused (BQ12), the address that a redirect points to (SN6) and a mark for a connection kept open (SE1). Those rows stand as the engine was read for this document, before that change; [follow-up 3](#14-proposed-follow-ups) names the fields. They were read on `dev` and not seen running: using them is the blocker's work (#248).*

(Changed after the legal review.) The row of the job is as it was written. The job now also needs the fixed words of the notices and the licence text as files in the repository (BJ8), a store in which published files and its records are kept for years (BJ9), and room for the copies of two repositories (BJ11); the check of a release (BT7) needs the package and its licence field. [Follow-ups 4 and 14](#14-proposed-follow-ups) have them.

## 12. For the owner, and for the legal counsel

**No decision is needed to merge this document.** It specifies something that cannot be built until there is a blocker, and cannot be shipped until the questions below are answered (changed after the legal review: they are answered, and it cannot be shipped until the things the answers ask for are built, BL5). Four things were the owner's to know when this was written, and a fifth has come with the answers (changed after the legal review).

1. **No list may be shipped yet** (BL5, section 3.5). For the six lists that this document takes, the publishers state licences that name conditions for passing a list on (section 3.3). What those conditions ask of this project has to be answered in writing first. The questions are put now so that the answers are there when the blocker is built. (Changed after the legal review.) The answers are there. What they ask for is in this document, and has to be built before a list is shipped.
2. **Peter Lowe's list needs a person.** No licence was found for it (section 3.3). The plainest way to make it clear is to ask its writer, which is a letter from the project and so somebody's task. Until then it is left out, and about half of what it would stop is stopped by the other lists (section 3.4). (Changed after the legal review.) Question 5 is answered: the list stays out until its writer has been asked and has said in writing that it may be passed on. Sending that letter is for the owner, if the list is wanted.
3. **The lists cost traffic.** A copy that keeps its lists up to date fetches the whole file each day the lists change, and they change most days: each of the six had been changed on the day it was counted (`measured.json`). At today's size that is about 1.9 MB a day for each such copy, or about 19 GB a day for every 10,000 of them; the second figure is arithmetic, not a measurement. Publishing a new file less often than daily would cost less, and the quick fixes would arrive later (BJ1).
4. **The job needs a machine, and somebody who is told** when a list is held (BJ7). That is one more reason for the host of [note 1 of section 15 of own requests](own-requests.md#15-for-the-owner-and-for-the-lawyer). (Changed after the legal review.) It also needs a place where published files are kept for three years after they were last offered and its records for ten (BJ9), and room for copies of two repositories (BJ11).
5. **Three values in the notices are the owner's to give** (changed after the legal review: a new note). The notices and the page of licences say PLACEHOLDER in three places: the registered name of the makers, the address of the repository, and an address to which questions about the lists and their licences can go (sections 3.6 and 6.3). No release with lists goes out while one of them is left (BT7).

**Questions for the legal counsel.** They are questions. This document does not answer them, and gives no reasons of law. They are the author's guesses at what has to be settled, and there may be others. The column "Waits for it" says what in this document waits for the answer. (Changed after the legal review.) The legal counsel has been through all nine, and its memo is kept privately. The column "Status" is new: it says whether a question is answered, and which places of this document changed with the answer. It gives no answer's reasons, and "Waits for it" stands as it was written.

| # | Question | Waits for it | Status |
| --- | --- | --- | --- |
| 1 | EasyList and EasyPrivacy are offered under either of two licences. Under which do the makers take them, and what must the lists file, the browser's package, the page of licences and the host carry because of it? | BL5 for those two lists; the texts that #179 ships | Answered. Changed with it: the notices and the licence text (BF2, BF4, BC5, BC6, BJ2, BJ8), the page of licences (BL8, section 3.6) and the release check (BT7) |
| 2 | May lists under different licences stand in one file, each unchanged and each with its own notices, beside the makers' own list under the project's licence? | BF2. If not, each list is a file of its own, and the index has to name several: a change to own requests | Answered. The lists stay in one file (BF2) |
| 3 | Does putting the lists file inside the browser's package, or reading it into the running browser, ask anything of the browser's own files, which are under the Mozilla Public License 2.0? | BJ10, and rule UV6 of own requests | Answered. Changed with it: the lists file is a file of its own in the package (BJ10, BF6, BT7, and rule UV6 of own requests) |
| 4 | The lists are passed on unchanged, and the browser uses some of their rules and not others (BK3); the job may pass on a list's copy of an earlier day (BJ3 to BJ6). Does either count as changing a list? | BF3, BL8: what the page of licences says | Answered. Changed with it: BF3 says one thing more, and the page says which rules the browser uses (BL8) |
| 5 | Peter Lowe's list: is the sentence on its homepage enough to pass the list on, and does the licence page of the same site bear on it? Or must its writer be asked? | The list's row in section 3.2 | Answered. The list stays out until its writer has been asked and has said in writing that it may be passed on ([follow-up 9](#14-proposed-follow-ups)) |
| 6 | Would this project's use of a list be "commercial" in the sense of the licences of Disconnect's and DuckDuckGo's lists, given that the roadmap rules out advertising and paid features and does not rule out an arrangement with a search engine? | Those two rows. Nothing is built on them | Answered for this document: the two lists stay out. Open only if Disconnect's or DuckDuckGo's lists are ever wanted, and not before |
| 7 | The EasyList Cookie List: its header names one licence, and its publisher's licence page names two others for its repository and says that some lists may be under other conditions. Which holds for this list? | That row, if hiding consent banners is ever wanted | Answered. Nothing changes: that row is as it was |
| 8 | The harmless copies and the scripts that some rules name are files of the uBlock Origin project's program. May they be shipped inside this browser? | Two rows of section 5.2: the copy for a stopped request, and scripts in pages | Answered. Nothing changes now: the first version gives no copy and runs no script (BK3), and the two rows stay as they are |
| 9 | What must the makers' host offer besides the lists file, given that it passes the lists on to every copy that asks: the licence texts, a notice, the lists as they were on an earlier day? And for how long must published files be kept? | BJ9; the list for whoever sets up the host (test UT10 of own requests) | Answered. Changed with it: the notices and the licence text are inside every lists file (BF2), and BJ9 has its times |

## 13. Settings this specification needs

It needs no new setting. `blocking.enabled`, `blocking.off_for_sites` and `blocking.update_lists` are specified elsewhere, and there is no setting for the choice of lists (BL6), for the limits of section 7 or for the job.

The browser keeps these things in the profile for its own use, and sends them to nobody:

| Kept | Why |
| --- | --- |
| The newest lists file that was fetched and passed every check | BC9 |
| The length, the SHA-256 and the date it was accepted with | BC2, BC5 |
| The SHA-256 of a fetched file that arrived as the index names it and failed a later check | BC10: it is not fetched a second time. Forgotten when the browser is updated, since a newer version may be able to use the file |
| A compiled copy of the lists, if the blocker keeps one | BF6: made on the computer, never fetched, never in the package (changed after the legal review), and made again if it does not load |

## 14. Proposed follow-ups

None had been filed when this was written. *Since then the blocker has its issue, #248 (follow-ups 1 and 16); the engine's part was done in #249 (follow-up 3); #77 took up follow-up 11; and follow-ups 2, 7 and 13 were done in the pull request of issue #252.*

1. **The blocker:** a piece of work of its own, with the choice of the library, the reading of conditions (BK4), the checks of section 7 and tests BT1 to BT5 and BT8. By the roadmap a new dependency gets a second review. *It is issue #248; follow-up 16 has what the legal review added for it.*
2. **For the site button's specification:** its section 12 can now say that, by reading, the window is asked before a kept copy is used; its rule SE1 lacks the two words of BQ11; its rule SN1 speaks of a request that "a page in this tab tried to make", which should also cover a request that the engine makes for the page, such as its icon (section 9.2); beside its rule SN5, which counts every attempt, it should say that a stop made while reading ahead or for a background refresh is not counted (BQ3, BQ6); and its rule SN6 cannot be carried out until the engine hands over the address that a redirect points to (section 11). *Done in the pull request of issue #252:* [the site button](ux/site-button.md) has the notes in its rules SE1, SN1, SN5 and SN6 and in its section 12, and since issue #249 the engine hands over the address that a redirect points to.
3. **For the engine:** a field in what the window is given about a request that tells reading ahead and a background refresh from a page's own request (BQ3, BQ6); one that tells a connection kept open; the address that a redirect points to; and no question, or a mark, for a request that the engine has already refused (BQ12). *Done in issue #249:* `WebResourceRequest` has `is_reading_ahead`, `is_background_refresh`, `keeps_connection_open`, `redirect_url` and `is_already_refused`; the window is still asked about a refused request, and the mark says it need not be counted. A `<link rel="prefetch">` that a page writes is the page's own request and is not marked as reading ahead.
4. **The makers' job:** the program, its table, its set of requests and test BT6; where it runs, and who is told (note 4 of section 12). (Changed after the legal review.) Also: the fixed words of the notices, the address for questions and the licence text, as files in the repository (BJ8); a store in which each published file is kept for three years after it was last offered, and the job's records for ten (BJ9); and the copies of the two repositories (BJ11).
5. **For #179, licences and notices:** the lines of section 3.6, read from the lists file in use, and the licence texts that question 1 turns out to need. (Changed after the legal review.) It is one text, the GNU General Public License, version 3 (section 3.6). #179 also gets: the package's licence field (BT7); the button that shows the licence text with no network (BL8); and the question whether the package's own notices file should have a part for the lists, made at build time from the notices of the lists file that goes into the build. No rule of this document asks for that part, and BT7 does not look for it.
6. **For #221, the updater:** the job hands over a file, its length, its SHA-256 and its date, and holds no key (BJ8); the SHA-256 of the lists file inside a build goes into the component list (BJ10).
7. **For the specification of settings:** its line under the date of the lists, "The lists could not be updated since {date}.", is tied to checks that did not work. A file that arrives and cannot be used (BC10) leaves the date standing just the same, and the line should cover it. *Done in the pull request of issue #252:* [rule EP7 of settings](ux/settings.md#52-privacy-and-protection) covers it.
8. **For the legal counsel:** the nine questions of section 12. (Changed after the legal review: all nine are answered, and issue #252 lists what changed.)
9. **Peter Lowe's list:** a letter to its writer, if the answer to question 5 is that he must be asked (note 2 of section 12). (Changed after the legal review: it is. Sending the letter is for the owner, and only if the list is wanted.)
10. **Further kinds of rule,** each by a change to this document first (BK3): hiding parts of pages, which also means finding the way into a page; removing parts of addresses; the harmless copies, after question 8.
11. **For #77, the broken-site flow:** a report that a site does not work should say which lists file was in use, by its date, if the person agrees to send it; and what the browser does about a dangerous site (BQ5). *Taken up in [the broken-site flow](ux/broken-site.md), issue #77.*
12. **Delete the model** in `docs/design/blocker-lists/model/` when tests BT1, BT6 and BT7 exist (changed after the legal review: BT7 is new in this line, since the model now works the checks of a release).
13. **For the specification of own requests:** its section 3.2 says when the lists file is fetched. BC10 and section 7.4 add that a file is not fetched when the index names it as too large, as older than the lists in use, or as one that this version could not use. Row 8 of its section 6.3 says that a file with the right length and SHA-256 is used; the checks of section 7 come after those two. *Done in the pull request of issue #252:* notes under the tables of sections 3.2 and 6.3 of own requests.
14. **Release checks:** test BT7, beside the checks of a release that test UT9 of own requests already lists. (Changed after the legal review.) BT7 checks more than it did, and [section 10.1](#101-the-checks-of-a-release-worked) works it.
15. **The fixed words of the notices and the licence text, as files in the repository** (changed after the legal review: this item and the next two are new): with the job (follow-up 4). The words are those of section 6.3, with the paragraphs of EasyPrivacy and of the three other lists of the uBlock Origin project in the two forms shown there; the expected length and SHA-256 of the licence text are those of section 3.6.
16. **For the blocker (#248):** the notices as a part of the file: checks BC5 and BC6 as they now stand, rows 25 to 29 of section 7.2, and the three new entries of a list. The lists file is read from the package, where it lies beside the program, and is never built into the program; only its length, its SHA-256 and its date are (BC2, BJ10). No compiled copy of the lists goes into the package (BF6; rows 2 to 4 of section 10.1). And the page of licences is handed the notices of the file in use, so that it can show the licence text (BL8, section 6.3).
17. **For the owner:** the three values of note 5 of section 12.

## 15. Assumptions and limits

- **Nothing here has been built.** There is no blocker, no lists file, no job and no host. The tables of sections 3.2, 3.5, 4, 5.2, 5.3, 7.2, 7.3, 7.4, 8.3, 8.4, 9.2, 9.3, 9.4 and 10.1 and the three drawings (changed after the legal review: two tables and a drawing more) come from a model in another language than the browser's, with a blocker of its own that knows a few shapes of rule and is no blocking library.
- **This document is not legal advice, and contains no legal text of its author's.** (Changed after the legal review: the heading used to end "and contains no legal text"; it now shows the legal counsel's wording of the notices and of the page of licences, as examples. Those words are not this document's.) "May others pass it on?" in section 3.2 is what a publisher's statement says on its face. What a licence asks of the makers was not worked out here. The questions of section 12 are the author's guesses at what the legal counsel will want to settle.
- **The legal counsel could not be asked while this was written.** The ticket allows a short question to the counsel; the tool for it was not there in this run. The questions are in section 12 and in the hand-over. (Changed after the legal review: the counsel has answered since; section 12 has the status of each question.)
- **A publisher's statement is a statement of that day.** Every page and file was read on 11 December 2026. None of the licence pages and licence files bears a date that was relied on. A licence can change; BJ4 is the watch on it.
- **The lists were counted, not read by a blocker** (section 3.4). The counts come from regular expressions over the lists as they were on 11 December 2026, and the lists change daily. The share of Peter Lowe's hosts that are already stopped counts only rules that name a host and nothing more.
- **No library was built or run.** What is said of the assumed library is from its documentation[17][18][19] and from reading four files of its published source, version 0.13.7: `request.rs`, `blocker.rs`, `lists.rs` and `filters/network.rs`. That it takes a line of a condition for a comment is concluded from a search of the whole of that source, which found nothing; a search that finds nothing does not prove that nothing is there.
- **The engine's code was read, not run** (section 11), at the two commits that section names.
- **What other blockers use from the start** is taken from uBlock Origin's own table of lists, by counting the entries that are not marked `off`, and from one sentence of Brave's.[6][14] Nothing was seen running, so the mark (seen), which the sibling documents use, appears nowhere in this one.
- **How long the blocker takes to build its rules from 6 MB of lists was not measured.** BF6 and BQ1 depend on it.
- **Judgements, not findings:** which six lists are taken, and that the four others that may be passed on are not (BL4); that a licence which forbids commercial use counts as "not clearly" (BL3; changed after the legal review: this used to add "until question 6 is answered", and it holds whichever way that question goes); that a release waits for written answers and, changed after the legal review, for the things they ask for to be built (BL5); that the makers' own list only mends (BL7); that the first version stops and lets go and does nothing else (BK1, BK3); that no name of a condition holds until someone sets the table, and that neither side of a condition that cannot be read is used (BK4); gzip and one line of JSON (BF2; changed after the legal review: "the lists unchanged" stood here as a judgement, and BF3 now says that it is not one); up to 32 examples and up to 32 lists (BF5, BC5); 16 MiB and 64 MiB (BC1, BC3); that the kept file is checked again at each start (BC2); that a file which cannot be used is not fetched twice, and that the check which brought it counts as one that worked (BC10); the three rounds of BJ6; once a day, half and double, 14 days (BJ1, BJ5, BJ7); that requests wait at a start (BQ1); what is counted and what is not (BQ3, BQ6, and the icon in section 9.2); that a call's server is asked about by its host (BQ9); the two words of BQ11; and the layout of section 3.6 (changed after the legal review: this used to read "the words of section 3.6", and its sentences are now the legal counsel's).
- **Judgements that came with the changes after the legal review** (changed after the legal review: a new item): that the form keeps the number 1 (BF1); that a list without a copyright line or without the place of its files is not used (BC6); that the browser checks the notices and does not read into them (section 6.3); that no line of the notices is longer than 78 characters; that a copy whose repository state cannot be read is held, and that a copy of a repository which cannot be brought up to date holds nothing (BJ11); that a missing value, a publisher without a paragraph or a wrong licence text stops the job (BJ8); what "offered" covers in BJ9; that a PLACEHOLDER stops a release (BT7); that the browser may look for the dividing line of the notices and for nothing else in them (section 6.3); the identifiers that stand for the lists' licences in the example of BL7 and in section 10.1; and that the repository requests of BJ11 follow BJ3. The times of BJ9, the words of the notices and the sentences of the page are not judgements of this document: they are the legal review's.
- **The licence text was measured once** (changed after the legal review: a new item). Its length and its SHA-256 are those of the file at the address of source 2 on 11 December 2026, fetched by `measure.mjs licence`. The job does not fetch that address: it compares its own file with the expected values, and stops if they differ (BJ8). A change of the text at that address changes nothing by itself; the expected values change by pull request.
- **Nothing of the changes has been built** (changed after the legal review: a new item): no job, no notices, no release check. The blocker is being built under issue #248, against this document as it stood before these changes; follow-up 16 says what is new for it.
- **A site can tell that a request was stopped,** and so that a blocker is at work and roughly how new its lists are. [Section 17 of own requests](own-requests.md#17-assumptions-and-limits) says the same. Nothing here hides it.
- **The made-up values** are the names that end in `.example` and `.invalid`, the three short lists of the model with their rules, the issue numbers in the makers' own list, the dates of March 2027, the files of section 7.2, the days of section 8.3 and, changed after the legal review, the days of section 8.4, the packages of section 10.1 and the stand-in for the licence text.

## Sources

Each was fetched on 11 December 2026. Under each source stand the sentences this document relies on, copied from the page and compared with the page's text by a program. That check shows the sentence was on the page. Whether it supports what is said here is the author's reading.

<!-- sources: generated from the ledger -->

- [1] https://easylist.to/pages/licence.html — EasyList: EasyList Repository Licences
  - "Unless otherwise noted, the contents of the EasyList repository (https://github.com/easylist) is dual licensed under the GNU General Public License version 3 of the License, or (at your option) any later version, and Creative Commons Attribution-ShareAlike 3.0 Unported, or (at your option) any later version."
  - "You may use and/or modify the files as permitted by either licence; if required, "The EasyList authors (https://easylist.to/)" should be attributed as the source of the material."
  - "Please be aware that files hosted externally and referenced in the repository, including but not limited to subscriptions other than EasyList, EasyPrivacy, EasyList Germany and EasyList Italy, may be available under other conditions; permission must be granted by the respective copyright holders to authorise the use of their material."
- [2] https://www.gnu.org/licenses/gpl-3.0.txt — Free Software Foundation: GNU General Public License, version 3
  - "You may convey verbatim copies of the Program's source code as you receive it, in any medium, provided that you conspicuously and appropriately publish on each copy an appropriate copyright notice; keep intact all notices stating that this License and any non-permissive terms added in accord with section 7 apply to the code; keep intact all notices of the absence of any warranty; and give all recipients a copy of this License along with the Program."
- [3] https://creativecommons.org/licenses/by-sa/3.0 — Creative Commons: Deed, Attribution-ShareAlike 3.0 Unported
  - "Share — copy and redistribute the material in any medium or format for any purpose, even commercially."
  - "Attribution — You must give appropriate credit, provide a link to the license, and indicate if changes were made."
  - "ShareAlike — If you remix, transform, or build upon the material, you must distribute your contributions under the same license as the original."
- [4] https://raw.githubusercontent.com/uBlockOrigin/uAssets/master/LICENSE — GitHub: uBlockOrigin/uAssets, LICENSE
  - "GNU GENERAL PUBLIC LICENSE Version 3, 29 June 2007"
- [5] https://raw.githubusercontent.com/uBlockOrigin/uAssets/master/README.md — GitHub: uBlockOrigin/uAssets, README
  - "It is preferred to fix filter issues in EasyList."
  - "The EasyList-compatible fixes for high-traffic websites are added to uBO filters until they become added to EasyList."
- [6] https://raw.githubusercontent.com/gorhill/uBlock/master/assets/assets.json — GitHub: gorhill/uBlock, assets/assets.json (uBlock Origin's table of lists)
  - ""title": "Peter Lowe’s Ad and tracking server list","
  - ""title": "Online Malicious URL Blocklist","
- [7] https://pgl.yoyo.org/adservers — Peter Lowe: Blocking with ad server and tracking server hostnames
  - "Feel free to combine this list with yours or lists from other sites and put it up on the web, though!"
- [8] https://pgl.yoyo.org/license — Peter Lowe: The McRae General Public License (version 4.r53)
  - "This license applies to any work containing a notice placed by the copyright holder (that would be ME) saying it is uses the McRae General Public License."
  - "This license stipulates that it is strictly forbidden to redistribute or use the work in any manner that could possibly be construed as making anybody any money"
- [9] https://raw.githubusercontent.com/disconnectme/disconnect-tracking-protection/master/README.md — GitHub: disconnectme/disconnect-tracking-protection, README
  - "The Tracker Protection lists are licensed under the Creative Commons Attribution-NonCommercial-ShareAlike 4.0 International License."
- [10] https://raw.githubusercontent.com/mozilla-services/shavar-prod-lists/master/README.md — GitHub: mozilla-services/shavar-prod-lists, README
  - "Firefox's Enhanced Tracking Protection features rely on lists of trackers maintained by Disconnect."
  - "Mozilla does not maintain these lists."
- [11] https://creativecommons.org/licenses/by-nc-sa/4.0 — Creative Commons: Deed, Attribution-NonCommercial-ShareAlike 4.0 International
  - "NonCommercial — You may not use the material for commercial purposes."
- [12] https://raw.githubusercontent.com/duckduckgo/tracker-blocklists/main/README.md — GitHub: duckduckgo/tracker-blocklists, README
  - "DuckDuckGo Tracker Blocklists are licensed under the Creative Commons Attribution-NonCommercial-ShareAlike 4.0 International License."
- [13] https://raw.githubusercontent.com/AdguardTeam/AdguardFilters/master/LICENSE — GitHub: AdguardTeam/AdguardFilters, LICENSE
  - "GNU GENERAL PUBLIC LICENSE Version 3, 29 June 2007"
- [14] https://raw.githubusercontent.com/brave/adblock-lists/master/README.md — GitHub: brave/adblock-lists, README
  - "Brave heavily uses the community-maintained EasyList, EasyPrivacy and uBlock Origin filter lists by default to block ads and trackers."
- [15] https://raw.githubusercontent.com/brave/adblock-lists/master/LICENSE — GitHub: brave/adblock-lists, LICENSE
  - "Mozilla Public License Version 2.0"
- [16] https://gitlab.com/malware-filter/urlhaus-filter/-/raw/main/README.md — GitLab: malware-filter/urlhaus-filter, README
  - "Creative Commons Zero v1.0 Universal and MIT License"
- [17] https://docs.rs/adblock/latest/adblock/struct.Engine.html — docs.rs: adblock, struct Engine
  - "For performance optimization reasons, the Engine is not designed to have rules added or removed after its initial creation. Making changes to the rules loaded is accomplished by creating a new engine to replace it."
  - "There is no guarantee that later versions of the format will be deserializable across minor versions of adblock-rust; the format is provided only as a caching optimization."
  - "A local rewrite of the stored file is outside this crate’s threat model."
- [18] https://docs.rs/adblock/latest/adblock/lists/struct.FilterSet.html — docs.rs: adblock, struct FilterSet
  - "Filters that cannot be parsed successfully are ignored."
- [19] https://docs.rs/adblock/latest/adblock/resources/struct.PermissionMask.html — docs.rs: adblock, struct PermissionMask
  - "In practice, permissions are used to limit the risk of third-party lists having access to powerful scriptlets like uBlock Origin’s trusted-set-cookie, which has the ability to set arbitrary cookies to arbitrary values on visited sites."
- [20] https://raw.githubusercontent.com/brave/adblock-rust/master/README.md — GitHub: brave/adblock-rust, README
  - "uBlock Origin syntax extensions"
  - "adblock-rust uses uBlock Origin-compatible resources for scriptlet injection and redirect rules."
- [21] https://docs.rs/adblock/latest/src/adblock/request.rs.html — docs.rs: adblock, source of request.rs
  - "is_supported = is_http \|\| is_https \|\| is_websocket;"
- [22] https://docs.rs/adblock/latest/src/adblock/blocker.rs.html — docs.rs: adblock, source of blocker.rs
  - "It's acceptable to pass no redirection if no matching resource is loaded."

<!-- sources: end -->
