<!-- Copyright (c) Preck.Dev

     This Source Code Form is subject to the terms of the Mozilla Public
     License, v. 2.0. If a copy of the MPL was not distributed with this
     file, You can obtain one at https://mozilla.org/MPL/2.0/. -->

# Specification: the first-run screen: protection mode, privacy notice and terms

- **Status:** the specification since its pull request (#168) was merged on 10 December 2026; changed four times since (see "Changed", "Changed again", "Changed a third time" and "Changed a fourth time" below)
- **Date:** 10 December 2026
- **Issue:** [#129](https://github.com/Preckster/project-sisu/issues/129)
- **Changed:** 10 December 2026, after the legal review of this document (#172). Issue [#175](https://github.com/Preckster/project-sisu/issues/175) asks for nine changes. They are listed under [Changed after the legal review](#changed-after-the-legal-review), and each is marked "(changed after the legal review)" where it stands
- **Changed again:** 11 December 2026, after [the specification of the requests the browser makes on its own](own-requests.md) (#176) was merged. Issue [#218](https://github.com/Preckster/project-sisu/issues/218) asks for six changes here. They are listed under [Changed after the specification of own requests](#changed-after-the-specification-of-own-requests), and each is marked "(changed after the specification of own requests)" where it stands
- **Changed a third time:** 11 December 2026, after the legal review of the questions that [the specification of own requests](own-requests.md) puts to a lawyer (#176). The last point of issue [#233](https://github.com/Preckster/project-sisu/issues/233) names this document. What changed is listed under [Changed after the legal review of own requests](#changed-after-the-legal-review-of-own-requests), and each place is marked "(changed after the legal review of #176's questions)" where it stands
- **Changed a fourth time:** 1 January 2027, with #172: the facts of [section 5.4](#54-facts-the-notice-has-to-agree-with), and the rows of [section 7.2](#72-the-same-in-both-modes) on the search engine and on the name given to sites, follow what the browser does today. Each place is marked "(changed with #172, January 2027)" where it stands
- **Builds on:** [the UX direction](ux-direction.md), sections 5.6, 5.9, 5.12 and 5.13 and the owner's decisions 2 to 7 of its section 7; and [the specification of the site button](ux/site-button.md), section 5.4, section 13 and its follow-up 15
- **Touches:** #78 (the welcome page), #79 (settings), #77 (the broken-site flow), #76 (permission prompts), #75 (the site button), #73 (commands and keys), #72 ([the route for screen readers](accessibility-route.md)), #81 (the usability test), #82 (palette and sizes) and the installer, which has no issue yet; and, since the legal review, #176 (update checks and the blocker's lists, specified since in [a document of their own](own-requests.md)), #178 (the archive of the legal texts), #179 (licences and notices) and [the page about the headless program](../headless.md)

Before a person uses the browser for the first time, they see a short privacy notice, accept the terms of use, and choose one of two protection modes, **User-friendly** or **Privacy first**. The owner decided both on 10 December 2026 (decisions 3 and 6 of the UX direction). This document settles where and when that happens, what the screen looks like and says, what each mode sets, what happens when the mode is switched later, how the screen is used from the keyboard, what quitting does, and how the screen hands over to the welcome page. Each rule has a short name (FR2, FN10, FP1 and so on) so that code, tests and review comments can point at it. The names begin with F so that they cannot be confused with the rules of the address field or of the site button.

**It contains no legal text.** The privacy notice, the terms of use and the sentence that says what accepting means are for a lawyer and the owner to write. Here each is a placeholder that says so in capitals, and the browser must not be released while one is left ([FN9](#52-the-rules)). The team's legal counsel has since drafted them (#172). The drafts are not approved and are not in this repository, so the placeholders stay.

It is a specification for a browser that has no first-run screen, no settings, no blocker and no installer yet. Nothing in it has been tried with people. Where a number, an order or a wording is a judgement and not a finding, the text says so, and [section 18](#18-assumptions-and-limits) collects those places.

## In brief

| Question | Answer |
| --- | --- |
| Where does the choice happen? | In the Windows installer, when there is one and it is run with its screens. In every other case on the first start of the browser: a zip, a Linux package, a silent install, another account on the same computer. A person is asked each step in one place or the other, and not in both ([section 3](#3-where-and-when-the-screen-is-shown)). |
| What does the screen look like? | A window of its own, before any browser window, with two steps. Step 1 shows the short privacy notice and the terms, with a button to read each in full, and two buttons drawn alike: "Quit" and "Accept and continue". Step 2 shows the two modes with a short paragraph each, neither chosen, and "Start browsing" ([section 5](#5-step-1-the-privacy-notice-and-the-terms) and [section 6](#6-step-2-the-protection-mode)). |
| What does each mode set? | Four settings, in the table of [section 7.1](#71-what-each-mode-sets). User-friendly keeps cookies when the browser closes, keeps the cookies of an embedded site apart for each site it is shown in, and opens pages without encryption with the mark "Not secure". Privacy first deletes cookies and site data at every close, gives embedded sites no cookies, and asks before it opens a page without encryption. Both block ads and trackers. |
| What leaves the computer? | Nothing, in either mode, because of the mode. The mode and the acceptance are kept in the profile and are reported to nobody ([FR9](#31-the-rules), [FP3](#73-the-rules)). |
| Is a mode chosen in advance? | No. Neither is selected, neither is marked as recommended, and both are drawn alike. "Start browsing" with nothing chosen says what is missing ([FM2, FM8](#62-the-rules)). |
| What if the person quits? | The program ends. Nothing has been written to the computer and nothing has been sent, at either step: the acceptance of step 1 is not kept if the person quits at step 2. The next start shows the screen again ([FN10](#52-the-rules)). |
| Is the screen ever shown again? | Step 1 is, once, when an update brings terms or a privacy notice that changed in a way that matters. A correction of wording shows no screen and is listed under About ([FR11](#31-the-rules), [section 5.5](#55-step-1-shown-again); changed after the legal review). |
| Can the mode be changed later? | Yes, in Settings, under Privacy and protection. Nothing is deleted at the moment of switching. Switching to Privacy first asks first, because cookies and site data will be deleted when the browser is next closed ([section 8](#8-changing-the-mode-later)). |
| Does it work from the keyboard? | Yes, all of it. The order of focus is written down for every view, and eighteen runs of key presses are worked through ([section 10](#10-keyboard-pointer-and-focus)). |
| What comes after? | The browser's window, with the welcome page of #78 in its first tab. That page no longer offers a search engine and never mentions donations ([section 9](#9-from-the-screen-to-the-welcome-page)). It asks about the browser's own checks for updates and for newer lists, where they are off by default (changed after the legal review of #176's questions: a new sentence; FH7). |
| Can the engine do what the modes say? | Not today. For none of the four settings can the engine, as it stands, carry out both values ([section 14](#14-what-this-needs-from-the-browsers-engine-and-the-window)). A sentence on the screen must not be shipped before the browser does what it says ([FP4](#73-the-rules)). |
| What is for the owner? | Eight notes in [section 16](#16-for-the-owner-and-for-the-lawyer), none of which blocks building the screen. Seven were decided on 10 December 2026. The nine questions for the lawyer have been through the legal review (#172): seven have an answer that the screen can be built against, two are left to a qualified lawyer, and all nine go to one before any release. |

## Changed after the legal review

The team's legal counsel reviewed this document (#172). Its memo and its drafts of the texts are kept privately and are not in this repository. Issue [#175](https://github.com/Preckster/project-sisu/issues/175) lists nine changes that follow from the review. The table says what the specification now says for each, and where. None of it is legal text: the five placeholders of [section 12](#12-every-word-of-the-screen) stay until a lawyer and the owner have approved the drafts.

| # | Issue #175 names | What the specification now says | Where |
| --- | --- | --- | --- |
| 1 | FX3 and FT5 | The strings that are legal wording name the company that publishes the browser, and the two full texts give its registered details. No other string holds a name, and no string holds the product's | [FX3](#12-every-word-of-the-screen), [FT5](#135-ft5-the-words), [FL8](#4-the-window) |
| 2 | FR1 and note 3 of section 16 | Step 1 is shown again, once, at the first start of a version whose terms or privacy notice changed in a way that matters. The rule says what counts as such a change, where the line that says what changed comes from, that a correction of wording shows no screen, that every version is listed under About, and what "Quit" does there | [FR1, FR11](#31-the-rules), [FN13](#52-the-rules), [section 5.5](#55-step-1-shown-again), rows 13 to 20 of [section 3.3](#33-worked-starts), runs 15 to 18 of [section 10.3](#103-the-screen-from-the-keyboard-worked), notes 3 and 8 of [section 16](#16-for-the-owner-and-for-the-lawyer) |
| 3 | FR9 and FN8 | The record holds one entry for each time step 1 was finished: the terms that were accepted then, if any were, the notice that was shown, the date and who asked. No rule speaks of a notice that is accepted | [FR9](#31-the-rules), [FN8](#52-the-rules), [FI2](#32-the-installer), [section 15](#15-settings-this-specification-needs) |
| 4 | Section 12 and section 11 | The three short strings take the drafts as they are once these are approved, and are placeholders until then. The description of "Accept and continue" is the string `s1_accept_meaning`. Identifiers have the form `terms-0001` and `privacy-0001` | [FX6](#12-every-word-of-the-screen), [section 11](#11-what-a-screen-reader-is-given), [FN8](#52-the-rules) |
| 5 | Section 5.1 and FN1 | The short notice takes about nine lines at the width of the drawing, and the drawing leaves that room (changed after the legal review of #176's questions: about eight until then) | [Section 5.1](#51-what-it-looks-like), [FN1](#52-the-rules) |
| 6 | FI1 and FI5 | The installer's two steps come before it puts anything on the computer, or cancelling removes everything it put there; in either case it fetches nothing before the steps are finished. An installer that cannot keep to that asks nothing | [FI1, FI5](#32-the-installer), [FX5](#12-every-word-of-the-screen) |
| 7 | FN7 | The two files are `TERMS.txt` and `PRIVACY.txt`. The licences, the notices and the address of the source code are in a third file beside them, and under About | [FN7](#52-the-rules) |
| 8 | Section 5.4 and FX5 | The row on update checks points to their specification (#176), and the sentence "neither sends anything about you to the makers of this browser" is compared with that specification before it is shipped | [Section 5.4](#54-facts-the-notice-has-to-agree-with), [FX5](#12-every-word-of-the-screen), [section 7.2](#72-the-same-in-both-modes) |
| 9 | `docs/headless.md` | Two commands print the texts, a line in the help and version output names them, and the two files are in every package | [The page about the headless program](../headless.md#the-terms-of-use-and-the-privacy-notice), [FR10](#31-the-rules), note 5 of [section 16](#16-for-the-owner-and-for-the-lawyer) |

## Changed after the specification of own requests

When this document was written, nothing said how the browser checks for updates or brings the blocker's lists up to date, and four places here said that it was still to be specified. It now is, in [the specification of the requests the browser makes on its own](own-requests.md) (#176), which this document calls the specification of own requests: three requests, all to one host of the makers, about once a day and never at the moment of a start. That specification handed its follow-up 1 to this document ([its section 16](own-requests.md#16-proposed-follow-ups)), and the orchestrator decided the words of one row ([decision 6 on #176](https://github.com/Preckster/project-sisu/issues/176#issuecomment-7610684598)). Issue [#218](https://github.com/Preckster/project-sisu/issues/218) lists what follows from both. The table says what this document now says for each point, where, and which part of that specification it comes from.

What the screen does is unchanged, and of its words only one row of the comparison changed, by two words. Four places now point to that specification; one of them, the row of FX5, now also names the tests that have to pass before its sentence is shipped; and one test says for how long it watches. None of it is legal text, and nothing about a check for updates has been built.

| # | Issue #218 names | What this document now says | Where | It comes from |
| --- | --- | --- | --- | --- |
| 1 | The last row of section 5.4 | The row names the three requests and hands the rest to that specification's fifteen facts, N1 to N15, which take its place. The notice is compared with them line by line before release | [Section 5.4](#54-facts-the-notice-has-to-agree-with) | [Its section 11.1](own-requests.md#111-the-facts) for the facts, and [its section 11.4](own-requests.md#114-how-the-comparison-is-made) for how the notice is compared with them |
| 2 | The sentence under the table of section 7.2 | Both checks are specified, and the mode changes nothing in them. Whether a check is on in a new profile is set for each release, and until a qualified lawyer's written answer exists both are off (changed after the legal review of #176's questions: this cell used to say that both are on in a new profile, in both modes) | [Section 7.2](#72-the-same-in-both-modes) | [Its rule UO2](own-requests.md#91-the-rules), and its section 9 as a whole |
| 3 | The row of FX5 | What makes the sentence about the makers true now that requests are sent to them, what the sentence is silent on, who compares the two before release, and which tests have to pass first | [FX5](#12-every-word-of-the-screen) | [Its section 11.3](own-requests.md#113-the-sentence-on-the-screen) and [its rule UN2](own-requests.md#112-the-rules) |
| 4 | Follow-up 17 | That the specification exists, what was changed here because of it, and what is still owed before a release | [Follow-up 17](#17-proposed-follow-ups) | Its follow-up 1 |
| 5 | The row of the comparison | It reads "Sent about you to the makers of this browser", with "Nothing" under both modes as before | [Section 6.4](#64-the-comparison); the string `cmp_makers` in [section 12](#12-every-word-of-the-screen); the model, which now fails if the row is without those words | Recommendation 3 of [its section 11.3](own-requests.md#113-the-sentence-on-the-screen); decision 6 on #176 |
| 6 | Test FT2 | From when the run that finishes the screen is watched, until when, and what must be seen: nothing before 10 minutes have passed and, in a build that makes such requests, one check, begun no later than 70 minutes after the screen was finished, unless both switches are off or the computer sleeps first | [FT2](#132-ft2-nothing-written-nothing-sent) | [Its rules UW3 and UW4](own-requests.md#71-the-rules), row 2 of [its section 7.2](own-requests.md#72-worked-days), and [its rule UR5](own-requests.md#4-the-rules-about-the-list) |

Three additions are not among the issue's points and follow from them: a row in [section 2](#2-words-used-here) for the words "own request" and "a check", an item in [section 18](#18-assumptions-and-limits), and the second date in the sentence under the table of section 3.3, which says when the model was run.

The issue has a seventh point, which is not in this document: principle 4 of the UX direction now names the three requests as what goes out unasked ([section 5.1 of that document](ux-direction.md#51-principles); rule UR6 and follow-up 18 of the specification of own requests). That specification itself was not changed. Where it speaks of this document or of principle 4, it describes them as they were before this change: the row of the comparison in its earlier words (its "In brief", its rule UN2, its section 11.3 and its section 15), and the sentence that principle 4 used to end with (its rule UR6 and its follow-up 18). (Changed after the legal review of #176's questions: that specification has since been changed, for #233, and each of those places now says what #218 did.)

## Changed after the legal review of own requests

The seven questions that the specification of own requests puts to a lawyer have been through a legal review (#176). Its memo is kept privately, as that of #172 is. Issue [#233](https://github.com/Preckster/project-sisu/issues/233) lists the changes that follow from it in that specification, and its last point names this document. The table says what this document now says, and where. Each place is marked "(changed after the legal review of #176's questions)", so that it is not taken for one of the changes of #175. None of it is legal text: the placeholders of [section 12](#12-every-word-of-the-screen) stay placeholders.

| # | Issue #233 names | What this document now says | Where |
| --- | --- | --- | --- |
| 1 | Rule FN1 | The short notice takes about nine lines at the width of the drawing, and the drawing leaves that room | [Section 5.1](#51-what-it-looks-like), [FN1](#52-the-rules), the string `s1_privacy_short` in [section 12](#12-every-word-of-the-screen), and the model |
| 2 | The welcome page (#78): the sentence about the makers is not used alone | In a build that makes own requests, the welcome page does not show that sentence by itself. Beside it stand the two facts that requests of the browser's own go to its makers' server and that the server sees the address they come from, stated on the page, or the full privacy notice is one press away | [FH6](#9-from-the-screen-to-the-welcome-page); [rule UN5 of that specification](own-requests.md#112-the-rules) |
| 3 | The welcome page (#78): it is where the question of UO7 stands | A check that is off by default is asked about on the welcome page, once, with nothing chosen for the person | [FH7](#9-from-the-screen-to-the-welcome-page), [FN12](#52-the-rules); [rule UO7 of that specification](own-requests.md#91-the-rules) |

Other places here said what that specification used to say of the two checks: that both are on in a new profile, and that the lawyer had still to be asked whether the sentence about the makers may stand. They were changed with it: a row of "In brief", a row in each of the two tables of changes above and the paragraph under the second, the sentence under the table of section 3.3, FN12, the opening of section 9, the paragraph under the table of [section 7.2](#72-the-same-in-both-modes), the row of [FX5](#12-every-word-of-the-screen), test [FT2](#132-ft2-nothing-written-nothing-sent), items 2 and 17 of [section 17](#17-proposed-follow-ups) and [section 18](#18-assumptions-and-limits).

## Changed for the owner's design of the window

The owner's design of the main window (21 December 2026) draws the two steps, and where it differs from this document it wins (issue [#553](https://github.com/Preckster/project-sisu/issues/553), which built the screen). The rules below are not rewritten; this list says what holds in their place.

| Where | What the screen has |
| --- | --- |
| The title bar | The system's own, as FL1 says, and not the drawn one. The window's own bar, with its dragging, resizing and three buttons for the keyboard and a screen reader, is part of the main window's program; this screen is a program of its own that has none of it, and the system's bar gives all of it |
| Step 1 and step 2, the top | "Step 1 of 2" and "Step 2 of 2" stand over the heading, not at its right |
| Step 1, the buttons to the full texts (FN2) | Both read "Show the full text" and stand beside the heading of their part; a screen reader is given "Show the full text of the privacy notice" and "... of the terms of use" |
| The places for legal words (FN9) | Dashed boxes that read "[THE PRIVACY NOTICE, STILL TO BE WRITTEN]", "[THE TERMS OF USE, STILL TO BE WRITTEN]" and "[WHAT ACCEPTING MEANS, STILL TO BE WRITTEN]"; the full texts say the same of themselves. The check of a release looks for "STILL TO BE WRITTEN" and "PLACEHOLDER" (`etc/ci/check_legal_texts.py`). The identifiers of the marked places are `terms-0000` and `privacy-0000` |
| The buttons of a step (FN3) | Both or all three stand together at the right |
| The sentence about quitting (FN11) | Not drawn. It is the description of "Quit" for a screen reader |
| Step 2, the two lines above the choices (FM6) | Not drawn |
| Step 2, the descriptions (FM4) | As drawn: what happens to cookies and site data, then pages without encryption. The sentence on sites inside sites is not drawn |
| "Compare the two modes" | Reads "Compare the two" |

**The screen is switched off for now.** It is shown only when asked for (`--first-run`), a normal start goes on as before, and the release check of FN9 fails only a build that shows the screen by default (`SHOWN_BY_DEFAULT`); turning it on is a change of its own, after the texts of #172 are approved.

**What waits for the browser (FM5, FP4).** The browser does not yet ask before a page without encryption (`connections.https_only`), so neither description and no row of the comparison says anything about it until it does. The comparison has no row on embedded sites and none on blocking, which no published build does yet, and "Deleted" has no words about sites to keep, since there is no list of them yet.

**Not built yet:** step 1 shown again (FR11), the files and pages of the full texts and the public address with "Copy address" (FN7), the list of versions (FN13) and the installer's hand-over (section 3.2). Ctrl+A and Ctrl+C in a full text (section 10.1): the text cannot be selected or copied.

## Changed for the choice of the search engine

The owner's wish of 1 January 2027 (issue [#2667](https://github.com/preck-dev/project-sisu/issues/2667)) changes his decision 2 in one point: the person chooses the search engine on the screen. The rules below are not rewritten; this list says what holds in addition, or in their place.

| Where | What holds |
| --- | --- |
| The step | "Choose your search engine", after the two (FR3): with them it is "Step 3 of 3", and "Start browsing" of step 2 reads "Continue". **While the two wait for approved texts, an ordinary first start shows it alone**, with no step number, no "Quit" and no "Back". The check of a release for placeholders still guards the other two |
| What it shows | "… is set unless you choose another.", with the name of the default engine and neither "recommended" nor "best"; "You can change this in Settings."; whose words the short sentences are, and the engines of [the list](ux/search-engines.md) as in Settings, each with its level, its short sentence and "Details", one open at a time. All are drawn alike. There is no button to a policy, since nothing may leave to a website from here (FR2). Under the list, "How we decide" is folded up; one press shows the three questions |
| The window (FL) | With the list it opens 760 by 800 logical pixels, in the middle, and lower on a lower screen, so that all engines are seen at once, each on one line. In a window narrower than the column (640) the badge stands under the sentence. The step opens with the engine that is set in view |
| What is chosen | The default engine of [the list](ux/search-engines.md), in advance: one press of "Start browsing" goes on. FM2 and FM8 are about the mode only |
| When (FR1) | Only for a new profile (a data folder that is empty or not there yet), once. Not for a profile of an older version, a private window, a run that keeps nothing, an engine that the file beside the program sets, a run that ends by itself, a start with `--sandbox`, `--welcome` or `--licences`, or a start that names its folder (`--profile`), as tests and scripts do. With `--first-run` a named new folder is asked too |
| Closing it (FN10) | Alone, closing the window leaves the default engine in use and opens the browser; it is not asked again. After the two steps, closing quits and nothing is written, as before |
| What is written (FR5, FR9) | The setting `search.engine`, when the person goes on. A window closed alone writes the settings file without it, so no engine counts as chosen. Alone, no record of the screen is written, since nothing was accepted |
| If the screen fails | Alone, the browser opens all the same |
| Keys (10.1, 10.2) | Tab: the list (one stop), "Details" of each engine, then the buttons. Arrows choose an engine while the list has the keyboard, and else scroll, as do Page Up, Page Down, Home and End. Enter or Space on "Details" opens or closes. Escape does nothing |
| A screen reader (11) | A `RadioGroup` "Search engine"; each engine a `RadioButton` described by its level and short sentence, and by its details while they are open; after each a `Button` "Details of …", expanded or not |

## 1. What issue #129 asks for, and where it is

| Issue #129 and its ticket ask for | Where |
| --- | --- |
| Where the choice happens: the installer when there is one, otherwise the first start; seen once | [Section 3](#3-where-and-when-the-screen-is-shown): rules FR1 to FR11 and FI1 to FI6, and twenty-one worked starts in 3.3 |
| What each mode sets: a table of every setting, its value in each mode, and what leaves the computer in each | [Section 7.1](#71-what-each-mode-sets), and what is the same in both in [7.2](#72-the-same-in-both-modes) |
| Reasons and sources for the values, and for any claim about another browser | [Section 7.4](#74-why-these-values) and [7.5](#75-beside-the-other-browsers) |
| Neither mode chosen in advance, unless a reason is given | [FM2](#62-the-rules): none is given, and none is chosen |
| How each mode is described in plain English, one short paragraph each | [Section 6.1](#61-what-it-looks-like) and [6.3](#63-each-sentence-and-its-setting) |
| Both modes keep the rules of section 5 of the UX direction | [FP2](#73-the-rules) and the table of [7.2](#72-the-same-in-both-modes) |
| Changing it later, and what happens to existing cookies | [Section 8](#8-changing-the-mode-later): rules FC1 to FC11, five worked switches and five worked closes |
| The privacy notice and the terms: layout, buttons, keyboard use, full texts readable and linkable | [Section 5](#5-step-1-the-privacy-notice-and-the-terms); keyboard in [section 10](#10-keyboard-pointer-and-focus) |
| The legal wording is a placeholder | [FN9](#52-the-rules), and every placeholder in [section 12](#12-every-word-of-the-screen) |
| What happens if they quit | [FN10](#52-the-rules), and runs 3 to 7 and 13 of [section 10.3](#103-the-screen-from-the-keyboard-worked); at step 1 shown again, [FR11](#31-the-rules) and runs 16 and 18 |
| How the screen and the welcome page of #78 fit together | [Section 9](#9-from-the-screen-to-the-welcome-page) |
| English only, with all text in one place | [Section 12](#12-every-word-of-the-screen) |
| The screen works by keyboard alone; focus order is written down | [Section 10.2](#102-focus-order) |
| Nothing is chosen in the project's favour | [FM2, FM3](#62-the-rules), [FN5, FN12](#52-the-rules) and [FP7](#73-the-rules) |
| No product name | [FX3](#12-every-word-of-the-screen); the model checks every string |

The specification of the site button handed four questions to this document ([its follow-up 15](ux/site-button.md#15-proposed-follow-ups)). The answers:

| It asks | Answer | Where |
| --- | --- | --- |
| The names of the two modes as the panel shows them | "User-friendly" and "Privacy first", written exactly so, here as there | [FM1](#62-the-rules) |
| What each mode sets | Four settings | [Section 7.1](#71-what-each-mode-sets) |
| Whether the panel's line should say something when the person has changed single settings away from the mode's values | Yes. The proposal is ", with your changes" after the mode's name. That line's words belong to the site button's specification, so this is a follow-up for it and not a change made here | [FC7](#81-the-rules), [follow-up 3](#17-proposed-follow-ups) |
| Whether Privacy first, if it clears site data at close, adds a sentence to the panel's section about the site's data | It does clear, so yes: the sentence that specification already worded, "What sites store is deleted when you close the browser.", for that mode only. A switch to keep this one site is proposed with it | [FC8](#81-the-rules), [follow-up 3](#17-proposed-follow-ups) |

## 2. Words used here

| Word | Meaning |
| --- | --- |
| The screen | The first-run screen: the window with two steps that this document specifies. |
| Step 1, step 2 | The privacy notice and the terms; the protection mode. |
| Mode | One of the two protection modes. The names are the owner's: User-friendly, Privacy first. |
| Profile | The folder in which the browser keeps one person's settings and data, for one account on the computer. |
| The record | What the screen writes into the profile when it is finished ([FR9](#31-the-rules)). One entry is added to it each time step 1 shown again is finished (FR11). |
| Site name | As in [the address field's specification](ux/address-field.md#2-words-used-here): the public suffix and the one label before it. |
| A site shown inside another site | What a developer calls a third party: a page from one site name that is loaded inside a page from another, such as a video player, a map or a "like" button. The screen uses these words because "third party" explains nothing to most people (a judgement). In this document it is also called an embedded site. |
| Site data | What a site has stored on the computer through the browser: its cookies, the storage its pages can write to, and the cached copies of its files, as in [rule SD2 of the site button](ux/site-button.md#57-the-sites-data). |
| Closing the browser | The end of the program: the last window is closed, or the person quits ([FC9](#81-the-rules)). |
| The makers | Whoever builds and publishes the browser. The screen says "the makers of this browser". Only the legal texts name the company ([FX3](#12-every-word-of-the-screen)). |
| The installer | A program that puts the browser on a Windows computer and may show screens of its own. It does not exist yet. |
| Hand-over | What the installer leaves for the browser's first start: the answers it was given ([FI2](#32-the-installer)). |
| Placeholder | Text that stands where legal wording will be, and says so. |
| A change that matters | A change to the terms or to the privacy notice that changes what the text says, and not only how it says it ([FR11](#31-the-rules)). |
| The list of versions | Every version of the two texts that the browser knows, each with its identifier, its date and the line that says what changed ([FN13](#52-the-rules)). |
| Own request | A request that the browser makes on its own: neither a page nor the person chose its address. There are three: for a small signed file that says what is newest (the index), for the blocker's lists, and for a newer version of the browser. [Their specification](own-requests.md#32-the-three-own-requests) lists them. Where this document speaks of own requests, a check is the first of the three and whatever follows it; elsewhere the word has its ordinary sense, as in the checks of a release build. (Changed after the specification of own requests: a new row.) |

Names such as `example.org`, `example.net` and `tracker.example` are reserved for documents and tests and belong to nobody.[25]

## 3. Where and when the screen is shown

### 3.1 The rules

**FR1. Once for each profile, and step 1 once more for each change that matters.** The screen is shown when the browser starts with a profile that has no record. A profile that has a record does not show the two steps again: not after an update, and not when the wording of a text is corrected. One thing brings step 1 back, once for each such change: a version of the browser whose terms or privacy notice changed in a way that matters (FR11). (Changed after the legal review: this rule used to say that a profile with a record never shows the screen again, and left the changed texts to note 3 of [section 16](#16-for-the-owner-and-for-the-lawyer).) A person who deletes the profile has a new profile, and sees the screen again.

**FR2. Before anything else.** Until the screen is finished there is no browser window, no tab and no page; the engine is not started; no request leaves the program, for a page, for an update, for the blocker's lists or for anything else; and nothing is written to the computer, the profile folder included. [Test FT2](#132-ft2-nothing-written-nothing-sent) checks it from outside the program.

**FR3. Two steps, in a fixed order:** first the privacy notice and the terms, then the protection mode. It is the order of [section 5.12 of the UX direction](ux-direction.md#512-updates-and-attention). It also means that the browser holds no answer of the person's, not even a choice of mode, before they have accepted the terms under which it is used.

**FR4. A step that the installer has asked is not asked again** (FI2). When the installer asked both, the screen is not shown at all.

**FR5. One write, at the end.** Nothing is recorded step by step. When the last step is finished, the record is written once, and the mode's settings with it. Quitting at any point before that leaves the computer as if the browser had never been started: a person who pressed "Accept and continue" and then quit at step 2 has accepted nothing as far as the browser knows, and is asked again. Step 1 shown again keeps to this: its one entry is added to the record in one write, when that step is finished (FR11).

**FR6. No time limit, nothing that moves, no sound.** The screen waits for as long as the person likes.

**FR7. It works with no network.** Both full texts come with the browser ([FN2](#52-the-rules)).

**FR8. An address given at the start waits.** If the browser was started with an address, from the command line or because another program opened a link with it, the address is held and not loaded. It is loaded when the screen is finished ([FH3](#9-from-the-screen-to-the-welcome-page)) and dropped if the person quits.

**FR9. The answers stay on the computer.** The record holds: that the screen was finished; the mode; and one entry for each time step 1 was finished, in the browser or in the installer. An entry holds the identifier of the terms that were accepted then, the identifier of the privacy notice that was shown ([FN8](#52-the-rules)), the date, and whether the installer or the browser asked. An entry made when step 1 was shown again for a changed notice alone names no terms, since none were accepted then (FR11); the terms a person is held to have accepted are those of the last entry that names any. An entry is added each time, and none is overwritten. The notice is information that is shown to the person; nothing in the record says that it was accepted. (Changed after the legal review: the record used to hold "the identifiers of the two texts that were shown", once.) The record is kept in the profile with the other settings. It is not sent to the makers or to anyone else, at the time or later, and no count of how many people chose which mode exists anywhere.

**FR10. The window's self-check is not use by a person.** The self-check of the minimal window (`--check`, in [docs/shell.md](../shell.md#the-self-check-and-the-screenshot)) loads two test pages from the repository in a throwaway profile, and automated tests do the like. They must not stop at this screen. They start with a record that the test supplies for that one throwaway profile. How a test supplies it, and that no person can use the same way to skip the screen in a profile they keep, is for whoever builds the screen ([follow-up 9](#17-proposed-follow-ups)). The headless program for scripts and agents has no window at all, so it cannot show the screen, and it does not stop to ask. The two texts reach the people who run a published build of it by notice: two commands that print them, a line in its help and version output, and the two files of [FN7](#52-the-rules) in every package. [Its own page](../headless.md#the-terms-of-use-and-the-privacy-notice) says how. (Changed after the legal review: this used to be an open question. A qualified lawyer has still to confirm that notice is enough; [section 16](#16-for-the-owner-and-for-the-lawyer), note 5.)

**FR11. Step 1 again, once, after a change that matters.** (Changed after the legal review: a new rule. It settles note 3 of [section 16](#16-for-the-owner-and-for-the-lawyer).)

- **What counts.** A change matters when it changes what a text says, and not only how it says it. For the privacy notice that is a change in what the browser sends, to whom or why; in who is responsible; or in how a person uses their rights. For the terms it is a change in what a person may or must do; in what the company owes or answers for; in who the parties are; or in which law and which courts apply. A corrected spelling, a changed layout, a clearer sentence that states the same thing, or a new postal address is not such a change. Whether a new version is a change that matters is decided by those who write it, a lawyer and the owner, and never by the program: each version carries that mark in the list of versions ([FN13](#52-the-rules)). These criteria follow the legal review (#172), and a qualified lawyer has still to confirm them.
- **When.** At a start with a profile that has a record, the browser compares what the record says (FR9) with the list of versions it carries: the terms the person last accepted, and the notice they were last shown. If a version of the terms later than the one the person accepted, or a version of the notice later than the one they were shown, is marked as a change that matters, step 1 is shown before anything else, under the conditions of FR2: no browser window, the engine not started, no request, and nothing written until the step is finished. An identifier in the record that the browser does not know counts as such a change. Step 2 is not shown; the mode stays what it is.
- **What it shows.** Step 1 as in [section 5](#5-step-1-the-privacy-notice-and-the-terms), with the differences of [section 5.5](#55-step-1-shown-again). The heading, which is also the window's title, says which text changed. Under it, below the words "What has changed", stands one line for each version that matters, each after the name of its text: the lines of the terms first, and within a text the oldest first (the order is a judgement). Such a line comes with its version in the list of versions; it is legal wording, written with the version (FN9). For an identifier that the browser does not know there is no line to show, and the words "What has changed" are left out with it; the heading still names the text. The line "Step 1 of 2" is left out.
- **Changed terms are accepted; a changed notice is shown.** When the terms changed, the buttons are "Quit" and "Accept and continue", as at the first run, and nothing counts as accepted until the button is pressed (FR5). When only the notice changed there is nothing to accept: the right-hand button reads "Continue", and the sentence that says what accepting means is left out. That the button changes is a judgement. It follows from FR9, in which a notice is shown and not accepted.
- **Once.** When the step is finished, one entry is added to the record and nothing else in it changes. The browser then starts as on any other day, with its windows and tabs and no welcome page ([FH2](#9-from-the-screen-to-the-welcome-page)), and an address it was started with is opened (FR8). The same versions never bring the step back.
- **"Quit" there** ends the program, as in [FN10](#52-the-rules), and changes nothing: the record stays as it was, nothing in the profile is written or deleted, nothing is sent, and an address the browser was started with is dropped (FR8). A deletion that is still owed after a crash ([FC9](#81-the-rules)) waits until the step is finished. The next start shows the step again. The sentence above the buttons is "If you quit, nothing on this computer changes and nothing is sent. Your bookmarks, history and settings stay as they are." Until the step is finished, this version of the browser cannot be used with that profile; note 8 of section 16 says what that costs.
- **A correction of wording shows no screen.** The version gets a new identifier (FN8) and a line in the list of versions under About (FN13), and the record keeps the entry it has.
- **A changed notice never turns a sending on by itself.** Whatever the browser is to send that it did not send before is asked about where it happens, as a crash report is ([section 5.12 of the UX direction](ux-direction.md#512-updates-and-attention)). Describing it in a new notice is not asking.
- **Changes that matter should be rare,** since each one makes every person stop and read before they can go on. That is for the writers of the texts to know.
- **An installer that updates the browser does not ask this step.** The browser asks it at its first start afterwards. Whether an installer may ask it is for the installer's design ([follow-up 7](#17-proposed-follow-ups)).

**FR12. One screen for a profile.** While the screen is open, a second start with the same profile shows no screen: it asks the open one to come to the front, says on its standard error that the screen is already open, and ends with exit code 0. An address that the second start was given is kept, in memory only, and opened when the screen is finished, each in a tab of its own, in the order in which they came: behind the welcome page's tab or the window's first, and after the address of the first start (FR8). At most 20 such addresses are kept; a later one is dropped. No request is made for any of them while the screen is open (FR2). Closing a screen that asks only for the search engine goes on to the browser, and opens them too; "Quit" and closing at step 1 or 2 drop them, as they drop the address of the first start (FN10). (Changed with #2745: the address of a second start used to be dropped.) Where the system lets no program take the front, the window is marked as asking for attention. Nothing is written for this (FR2).

### 3.2 The installer

The installer is out of scope here, and nobody has designed it. These rules say what its two steps owe to this document, so that a person meets the same thing in either place.

**FI1. The same steps, the same words, the same rules.** An installer that is run with its screens shows step 1 and step 2 with the words of [section 12](#12-every-word-of-the-screen), taken from the same source as the browser's, in the same order, with nothing chosen in advance, with buttons drawn alike, and usable from the keyboard. If the installer's toolkit cannot do that, the installer asks nothing and the browser asks at first start. The two steps come before the installer puts anything on the computer: before a file is copied or a setting of the system is changed (changed after the legal review). FI5 says what is owed where they cannot come first. In either case the installer fetches nothing before the two steps are finished, because the sentence about quitting also says that nothing is sent.

**FI2. The answers are handed over to the account that gave them.** The installer leaves, where only the browser of the same account on the computer reads it: the mode, the identifier of the terms that were accepted, the identifier of the privacy notice that was shown, and the date (changed after the legal review: the two are told apart, as in FR9). On its first start in that account, the browser writes the record from the hand-over and goes on to the welcome page ([FH1](#9-from-the-screen-to-the-welcome-page)). The hand-over is used once and then removed.

**FI3. Everything else is asked at the first start.** That is: no installer (a zip, a Linux package); an installer run without its screens, which Windows' own package manager can do with an option that "suppresses all UI";[23] any other account on the same computer; and a start for which no hand-over is found.

**FI4. A hand-over is taken answer by answer.** Step 1 counts as asked only if the two identifiers handed over are those of the texts that the installed browser carries, or of earlier versions that differ from them only by corrections of wording (FR11; changed after the legal review, since a correction now gets an identifier of its own). Step 2 counts as asked only if a mode was handed over. A step that does not count is shown at first start; one that does is not. A hand-over that cannot be read counts for nothing.

**FI5. Quitting a step of the installer cancels the installation, and leaves the computer as it was.** (Changed after the legal review: this rule used to leave what a cancelled installation leaves behind to the installer.) Either the two steps come before anything is installed (FI1), or cancelling removes everything the installer has put on the computer. Removing does not undo a request, so in both cases nothing is fetched before the steps are finished. Only then is the sentence "If you quit, nothing is saved on this computer and nothing is sent." true in the installer, and FI1 asks for the same words there as in the browser. An installer that cannot keep to this, for instance one that has to download the browser before it can show anything, does not show the two steps: it asks nothing, and the browser asks at first start (FI3). In every case no hand-over exists after a cancelled installation.

**FI6. The installer sends nothing** on account of these two steps, and does not start the browser to ask them.

### 3.3 Worked starts

The table was produced by a small model of the rules, run on 10 December 2026 with Node 22.23.3, and again on 11 December 2026, when the last row of the comparison of section 6.4 was reworded. It was run once more on that day for #233, which changed the drawing of section 5.1 and none of these tables (changed after the legal review of #176's questions: a new sentence). The model and its output are in [first-run/model](first-run/model/README.md). It is a throwaway: these tables become unit tests ([section 13.1](#131-ft1-the-tables-of-this-document-as-unit-tests)), and the model goes when they exist. Ana and Ben are made-up people with an account each on one computer.

| # | The start | The screen shows | Then the welcome page | Why |
| --- | --- | --- | --- | --- |
| 1 | A zip, or a Linux package: there is no installer | step 1 and step 2 | yes | Nothing was handed over (FI3) |
| 2 | The Windows installer, run with its screens; the same account starts the browser | nothing | yes | The installer asked, and this account answered (FI2) |
| 3 | The Windows installer, run without its screens (a silent install) | step 1 and step 2 | yes | Nothing was handed over (FI3) |
| 4 | The installer asked Ana; Ben, who has another account on the computer, starts the browser | step 1 and step 2 | yes | The installer's answers belong to another account (FI2) |
| 5 | The installer asked, and the browser was replaced by a newer one before its first start, with newer terms that are a change that matters | step 1 | yes | The texts handed over differ from this browser's in a way that matters (FI4) |
| 6 | The installer's hand-over holds the texts and no mode | step 2 | yes | No mode was handed over (FI4) |
| 7 | The installer's hand-over cannot be read | step 1 and step 2 | yes | The hand-over holds neither answer (FI4) |
| 8 | The person quit at step 1 last time | step 1 and step 2 | yes | Quitting wrote nothing (FR5) |
| 9 | The person pressed "Accept and continue" last time and quit at step 2 | step 1 and step 2 | yes | Quitting wrote nothing, the acceptance included (FR5) |
| 10 | The screen was finished on an earlier start | nothing | no | The record is there (FR1) |
| 11 | The person deleted the profile folder | step 1 and step 2 | yes | The record went with the folder (FR1) |
| 12 | The window's self-check (`--check`), in its throwaway profile | nothing | no | The window's self-check is not use by a person (FR10) |
| 13 | The screen was finished; an update brought new terms, marked as a change that matters | step 1 again, with "Accept and continue" | no | The terms changed in a way that matters (FR11) |
| 14 | The screen was finished; an update brought a new privacy notice, marked as a change that matters; the terms are the same | step 1 again, with "Continue" | no | The privacy notice changed in a way that matters (FR11) |
| 15 | The screen was finished; an update brought new versions of both texts in which only the wording was corrected | nothing | no | Only the wording changed: a line under About, and no screen (FR11) |
| 16 | The screen was finished; two updates were installed before the next start, the first with a change to the terms that matters, the second with a correction of their wording | step 1 again, with "Accept and continue" | no | The terms changed in a way that matters (FR11) |
| 17 | The person quit at step 1 shown again last time | step 1 again, with "Accept and continue" | no | Quitting wrote nothing: the record is as it was (FR11) |
| 18 | Step 1 shown again was finished on an earlier start | nothing | no | The record names the texts this browser carries (FR11) |
| 19 | An older browser was put back over a newer one: the record names terms that it does not know | step 1 again, with "Accept and continue" | no | The record names a text that this browser does not know (FR11) |
| 20 | The screen was finished; an update brought new terms and a new privacy notice, both marked as changes that matter | step 1 again, with "Accept and continue" | no | Both texts changed in a way that matters (FR11) |
| 21 | The installer asked, and the browser was replaced by a newer one before its first start, with texts in which only the wording was corrected | nothing | yes | The texts handed over differ from this browser's only in wording (FI4) |

Rows 8 and 9 are FR5. Row 5 shows why the identifiers are handed over and not a plain "yes": the terms a person accepted in the installer, and the notice they were shown there, must be those that the browser carries. Row 5 keeps the mode from the hand-over, which is why only step 1 is shown.

Rows 13 to 21 were added after the legal review, and rows 13 to 20 are FR11. The later versions in them, `terms-0002`, `terms-0003` and `privacy-0002`, are made up. Row 14 is the start at which nothing is accepted, because only the notice changed. Row 15 shows no screen. In row 16 the newest version is only a correction, and the step is shown all the same, because of the version before it, which the person has not seen. Row 19 is the rule for an identifier that the browser does not know. Row 20 is the start with the third heading of section 5.5. Row 21 is FI4 beside row 5: a hand-over that is behind only by a correction of wording counts, and one that is behind by a change that matters does not.

## 4. The window

**FL1. A window of its own.** The screen is not a tab and not a page. It is drawn by the interface, like the toolbar, and it is the only window the program has until the screen is finished (FR2). It has the system's own title bar, and its title is "Before you start" followed by the application's name, which comes from the one constant that holds it ([item 1 of section 8 of the UX direction](ux-direction.md#8-what-the-minimal-window-of-55-should-already-respect)). When step 1 is shown again ([FR11](#31-the-rules)), the title is the heading of that step, followed by the application's name.

**FL2. One column that scrolls, with the buttons always in view.** The content is one column, 640 logical pixels wide at the ordinary text size and no wider than the window; the width is a judgement. When the content is taller than the window, because the window is small or the text is large, the part above the buttons scrolls and the row of buttons stays where it is. Text wraps; nothing is cut off. The screen is correct with text at 200%,[1] at 100%, 150% and 200% scaling, and in a window as small as the system allows.

**FL3. The buttons of a step are drawn alike.** Same height, same shape, same colours, same weight of text. No button is the default: Enter does nothing unless a button has focus ([section 10.1](#101-keys)). [Principle 7 of the UX direction](ux-direction.md#51-principles) asks that a "No" be as easy as the "Yes"; here that means "Quit" is not the grey one. Firefox's first-run box has one button, "Continue", and offers no other (seen).

**FL4. "Quit" is on both steps, in the same place, with the same word.** A control that does the same thing is named the same way wherever it appears.[1]

**FL5. A view opened from a step takes the step's place.** The two full texts and the comparison each replace the content of the window, and each has "Back", which returns to the step as it was left. No second window is opened, and nothing is drawn over the step.

**FL6. Nothing leads out of the window.** There is no link to a website, no "Learn more", and no help page: following one would send a request before the person has accepted anything (FR2). An address that the screen shows is text that can be copied ([FN7](#52-the-rules)).

**FL7. Sizes and colours come from the one palette** of #82: text at a contrast of at least 4.5 to 1, every control at least 24 by 24 logical pixels and preferably 32, a visible ring on whatever has focus, and light, dark and high-contrast variants.[1] Nothing on the screen is said by colour alone:[1] a chosen mode is a filled circle, and the message of FM8 is words.

**FL8. No name, no logo, no picture.** The name of the product is undecided, and the screen needs none: it says "this browser". When there is a name and a logo they come from one place, and whether this screen shows them is the owner's choice. No illustration is specified. The only name inside the window is the company's, in the legal texts ([FX3](#12-every-word-of-the-screen); changed after the legal review). The application's name stands in the title bar (FL1).

## 5. Step 1: the privacy notice and the terms

### 5.1 What it looks like

```text
+----------------------------------------------------------------------------+
| Before you start                                               Step 1 of 2 |
|                                                                            |
| Privacy notice                                                             |
|   [PLACEHOLDER: the short privacy notice, about nine lines of plain        |
|   sentences. To be written by a lawyer and the owner.]                     |
|   .                                                                        |
|   .                                                                        |
|   .                                                                        |
|   .                                   (room for about nine lines in all)   |
|   .                                                                        |
|   .                                                                        |
|   .                                                                        |
|   [ Read the full privacy notice ]                                         |
|                                                                            |
| Terms of use                                                               |
|   [PLACEHOLDER: a few lines that say what the terms of use are. To be      |
|   written by a lawyer and the owner.]                                      |
|   [ Read the full terms of use ]                                           |
|                                                                            |
| [PLACEHOLDER: the sentence that says what choosing "Accept and continue"   |
| means: that the person agrees to the terms of use, and that the privacy    |
| notice is information. To be written by a lawyer and the owner.]           |
|                                                                            |
| If you quit, nothing is saved on this computer and nothing is sent.        |
|                                                                            |
| [ Quit ]                                           [ Accept and continue ] |
+----------------------------------------------------------------------------+
```

The drawing is made by the model from the strings of [section 12](#12-every-word-of-the-screen), so the words here are the words there. The three texts in square brackets are placeholders, and are drawn in the browser exactly so until the real texts exist (FN9).

The seven lines of dots are not on the screen. They mark the room that the short notice takes: about nine lines at this width (changed after the legal review; the first drawing gave it two. Changed after the legal review of #176's questions: it was about eight, with six lines of dots). The step as drawn is 26 lines tall, where the first drawing had 18.

### 5.2 The rules

**FN1. The short notice is on the screen itself,** not behind a link. The owner's decision is that the person sees the privacy notice; a notice that has to be opened first is easily not seen. It takes about nine lines at the width of the drawing, and the lines about the terms take a few more. (Changed after the legal review: this rule used to count on about two lines, and on a step that needs no scrolling. Changed after the legal review of #176's questions: it then counted on about eight.) In a build in which a check for updates or for newer lists is on by default, the short notice also has to state the facts that [rule UN4 of the specification of own requests](own-requests.md#112-the-rules) names (changed after the legal review of #176's questions: a new sentence). Whether step 1 then fits a window of ordinary size without scrolling depends on the sizes of #82 and has not been tried. Where it does not fit, FL2 applies: the part above the buttons scrolls, and the buttons stay in view. The length is something for the writers of the notice to keep to, since every further line pushes the terms and the sentence about quitting further down.

**FN2. Each full text is one press away, and comes with the browser.** "Read the full privacy notice" and "Read the full terms of use" open the view of [section 5.3](#53-a-full-text). The texts are files inside the browser, so reading them sends nothing and needs no network (FR2, FR7).

**FN3. Two buttons, and no default.** "Quit" at the left, "Accept and continue" at the right, drawn alike (FL3). The order is that of the question in [rule SD3 of the site button](ux/site-button.md#57-the-sites-data), where the answer that changes nothing stands first. Focus starts on the heading and on neither button (FK2), so that neither answer is one key press away when the screen opens.

**FN4. "Accept and continue" goes on to step 2.** If the installer has asked for the mode (FI4), it finishes the screen instead. Its label is the same in both cases. At step 1 shown again there is no step 2: the button finishes that step, and it reads "Continue" when only the notice changed ([FR11](#31-the-rules)).

**FN5. No tick box, nothing ticked in advance, and no gate.** Accepting is pressing the button. The person is not made to scroll to the end of a text, to open the full texts, or to wait. Whether the law asks for more than a button is the lawyer's question ([section 16](#16-for-the-owner-and-for-the-lawyer)). If it does, the layout has room: a tick box goes above the buttons, not ticked, and "Accept and continue" pressed without it says what is missing, in the way of [FM8](#62-the-rules). Accepting terms is a legal commitment, the kind of action for which the W3C asks that it can be reversed, checked or confirmed;[1] here the person can go back from step 2, and nothing counts until the end (FR5).

**FN6. Reading is not accepting.** Opening a full text, copying its address or going back changes nothing.

**FN7. The full texts can be read and linked to, in four ways.**

| Way | What it is | When |
| --- | --- | --- |
| On the screen | The view of section 5.3 | Before accepting |
| As files beside the program | Two plain-text files, `TERMS.txt` and `PRIVACY.txt`, in the folder the browser is installed in, or at the top of the zip. The first line of each is its identifier (FN8) | Before starting, and on a computer without the browser |
| Inside the browser | Two pages of the browser's own, `about:terms` and `about:privacy`, reached from Settings, under About (#79) | At any time after the first run |
| On the web | One public address for each text and each of its versions, on the project's website, with an anchor for each heading so that one section can be linked to | At any time; it needs a website, which does not exist yet ([section 16](#16-for-the-owner-and-for-the-lawyer), note 6) |

On the screen the public address is shown as text, with a button that copies it. It cannot be opened from the screen (FL6): a person who wants to read the text on the web before accepting can do so in another browser or on another device.

The names of the two files are new (changed after the legal review: the files had none). They are a judgement: capitals so that the files stand out beside the program, as `LICENSE` does in the repository, and `.txt` so that a double click opens them on Windows. Below its first line each file holds the same text as the view of section 5.3, and a test compares them ([FT5](#135-ft5-the-words)). The headless program comes with the same two files ([its own page](../headless.md#the-terms-of-use-and-the-privacy-notice)).

**Where the licences, the notices and the address of the source code are found.** (Changed after the legal review: a new part of this rule.) The browser is open-source software, built from many parts that each come with a licence, and some with a notice. A build that is published says where its source code is, and carries those texts, in two places:

| Place | What it is | When |
| --- | --- | --- |
| Beside the program | A third file, next to `TERMS.txt` and `PRIVACY.txt`. It begins with the address of the source code, and holds the licence and the notices of every part of the build | Before starting, and on a computer without the browser |
| Inside the browser | A page of the browser's own with the same content, reached from Settings, under About (#79), where `about:terms` and `about:privacy` are | At any time after the first run |

The list is made from the build and not kept by hand. That, the name of the file and the address of the page are #179's. The first-run screen does not show the list and gains no control for it (FN12): the file is there before the first start.

**FN8. Each text has an identifier,** which is part of the text and is shown at its top. Identifiers have the form `terms-0001` and `privacy-0001`: the name of the text, a hyphen and four digits, counted up by one for each published version and never used twice. The short text on step 1 and the full text behind it are one text under one identifier, and are changed only together. The record keeps the identifier of the terms a person accepted and of the notice they were shown, each time (FR9), so that it can always be said which. Every published version is kept in an archive (#178). (Changed after the legal review: the form of the identifier used to be left to the writers of the texts, and this rule spoke of the text "a person accepted" for both.) The numbers in the examples of this document are made up; no text has been published.

**FN9. Legal wording is a visible placeholder, and a release with a placeholder in it must fail.** Five strings are legal wording: the short notice, the lines about the terms, the sentence that says what accepting means, and the two full texts. Each is the word PLACEHOLDER in capitals, what belongs there, and who writes it. They are drawn as they are, in the ordinary text colour, so that nobody takes a development build for the finished thing. The release build has a check that fails while any string contains the word ([FT5](#135-ft5-the-words)). Legal wording outside these five strings is held to the same rule: the line that says what changed, in each entry of the list of versions (FN13), the two files of FN7, and the line in the help of the headless program. Nobody on this project writes these texts but a lawyer and the owner. The five have been drafted in the legal review (#172). Until a lawyer and the owner have approved the drafts they are not in the repository, and the placeholders stay ([FX6](#12-every-word-of-the-screen)).

**FN10. Quitting ends the program, and leaves nothing.** "Quit", the window's own close button and the system's key for closing a window all do the same: the program ends at once, with no question, because there is nothing to lose. Nothing has been written to the computer (FR5), nothing has been sent (FR2), and an address the browser was started with is dropped (FR8). The next start shows the screen again from step 1. A way out that is clearly marked and costs nothing is one of the oldest usability rules.[5] At step 1 shown again there is a profile, and quitting leaves it exactly as it was ([FR11](#31-the-rules)).

**FN11. The screen says what quitting does,** in a sentence above the buttons, on both steps: "If you quit, nothing is saved on this computer and nothing is sent." It is not a tooltip. A person who is unsure about the terms should know that leaving is safe before they decide. Step 1 shown again has a sentence of its own, since there the profile exists and the person will want to know what becomes of it (FR11).

**FN12. Step 1 asks nothing else.** No switch for sharing data, because there is no data sharing to switch; no request to be the default browser, no import, no account, no newsletter, and no mention of donations (decision 4). The first-run flows of Firefox, Brave and Vivaldi each put several such questions there (seen); the welcome page of #78 holds the two that this browser asks at all. (Changed after the legal review of #176's questions: it also holds the question about the browser's own checks, for each check that is off by default; [FH7](#9-from-the-screen-to-the-welcome-page).)

**FN13. Every version of the two texts is listed under About.** (Changed after the legal review: a new rule.) The browser carries a list of the versions of each text, the oldest first. For each version the list holds its identifier (FN8); the date from which it applies; whether it is a change that matters ([FR11](#31-the-rules)); and, from the second version on, one line that says what changed. That line is legal wording and is written with the version (FN9). Settings, under About (#79), shows the list where `about:terms` and `about:privacy` are, and marks in it, from the record, the terms the person accepted and the notice they were shown, with the dates. For a correction of wording this list is the only place that tells of it. How the list is laid out, and its words, are #79's. Whether the browser also carries the full text of earlier versions, or only this list beside the archive of #178, is open ([follow-up 1](#17-proposed-follow-ups)).

### 5.3 A full text

```text
+----------------------------------------------------------------------------+
| Terms of use                                                               |
| Version: terms-0001                                                        |
|                                                                            |
|   [PLACEHOLDER: the full terms of use. To be written by a lawyer and the   |
|   owner.]                                                                  |
|   .                                                                        |
|   .                                              (the text scrolls here)   |
|   .                                                                        |
|                                                                            |
| This text is also at https://example.org/terms/terms-0001                  |
|                                                                            |
| [ Back ]                                                  [ Copy address ] |
+----------------------------------------------------------------------------+
```

The identifier and the address in this drawing are made up to show the layout.

- **The heading** is the name of the text, and the identifier stands under it (FN8).
- **The text** is in a region that scrolls and can hold focus, so that it can be read from the keyboard ([section 10.1](#101-keys)). It can be selected and copied. It is plain text with headings; it holds no links that open, and no pictures.
- **The address** under the text is the public address of exactly this version (FN7). "Copy address" puts it on the clipboard, and "Address copied." is shown beside the button and said to a screen reader without moving focus.[1]
- **"Back"** returns to step 1, with focus on the button that opened the text (FK4). Escape does the same.
- The view for the privacy notice is the same, with its own heading, text and address.

### 5.4 Facts the notice has to agree with

This is not wording. It is a list of what the product does, taken from [the roadmap's privacy commitments](../../ROADMAP.md#privacy-commitments) and the merged specifications, for the people who write the notice. If the notice says one thing and the browser does another, one of them is wrong and must change before release.

| Fact | Where it is stated |
| --- | --- |
| The browser sends no telemetry. A crash report is sent only if the person says yes to that report | The roadmap; [section 5.12 of the UX direction](ux-direction.md#512-updates-and-attention); #177, which is to specify the report |
| The interface itself sends nothing: opening a window, a tab, the settings or the address field causes no request | [Principle 4 of the UX direction](ux-direction.md#51-principles) |
| A search sends the text to the search engine that is set, when the person presses Enter: Brave Search, or another that the person chose from the list in Settings or at the first start. Brave Search as the one set at first was decided on 1 January 2027 (#2711). No address carries a code of a partner. Suggestions from a search engine are not built, and nothing is sent while the person types (changed with #172, January 2027) | [The search engines](ux/search-engines.md); [the address field](ux/address-field.md#55-what-a-search-sends), section 5.5 |
| The level that Settings shows for a search engine is a summary of what the engine's own privacy policy and the help pages it points to said on the day shown there. What the company does is not checked (changed with #172, January 2027) | [The search engines](ux/search-engines.md#how-an-engine-gets-its-level) |
| Every site a person visits sees their IP address, the kind of system, and the name and version of the browser and of its engine. Two words of Firefox's name stand beside them, for compatibility (changed with #172, January 2027) | [The user agent](user-agent.md#4-the-choice) |
| A site that is embedded in another one gets no cookies and keeps nothing on the computer, in both modes. The person can allow it for a site or for all; a private window always refuses. The HTTP cache and connections are kept apart by the site in the address field (#2738; changed with #172, January 2027) | [Embedded sites](third-party.md) |
| What is kept of a person's browsing is in one folder of their account and is not encrypted. Nothing of it is sent to the makers of the browser; cookies go back to the sites they belong to. What it holds, and for how long, is a list of its own (changed with #172, January 2027) | [The data folder](ux/data-folder.md#5-what-is-kept-of-websites-and-for-how-long) |
| Not built yet, so a notice for today's browser must not say that they happen: the checks for updates, the fetching of lists, and crash reports. The downloads hold no blocking lists, so nothing is blocked unless the person gives a list of their own (changed with #172, January 2027) | [Limitations](../limitations.md#the-window) |
| Pages in processes of their own change nothing in what is sent or kept, and are no protection against a harmful page. No text may present them as one (changed with #172, January 2027) | [The window](../shell.md#pages-in-content-processes-issue-2584) |
| The mode, and the record of which terms were accepted and which notice was shown, with the dates, are kept on the computer and sent to nobody | FR9 |
| By its specification, the browser makes three requests on its own and no others, all to one host of its makers: for a small signed file that says what is newest, for the blocker's lists, and for a newer version of the browser. What each holds, when it is made, what the host still sees and how each is switched off are the fifteen numbered facts, N1 to N15, of [the specification of own requests](own-requests.md#111-the-facts), which take the place of this row. One of them, N6, on who runs the host and what it records, cannot be supplied until there is a host. The roadmap commits to update checks that carry no identifier, and by those facts none does. Before release the notice is compared with the facts line by line, and the sentence "neither sends anything about you to the makers of this browser" with that specification's own table for it ([FX5](#12-every-word-of-the-screen)). (Changed after the specification of own requests: this row used to say that how the browser checks for updates, and how the lists are brought up to date, was still to be specified. Changed after the legal review: before that it said only that neither was specified) | [The specification of own requests](own-requests.md#111-the-facts): section 11.1 for the facts, [section 11.4](own-requests.md#114-how-the-comparison-is-made) for how the notice is compared with them, and [section 11.3](own-requests.md#113-the-sentence-on-the-screen) for the sentence; the roadmap's compliance table; [follow-up 3 of the site button](ux/site-button.md#15-proposed-follow-ups) |

### 5.5 Step 1, shown again

(Changed after the legal review: a new section. The rule is [FR11](#31-the-rules).)

```text
+----------------------------------------------------------------------------+
| The terms of use have changed                                              |
|                                                                            |
| What has changed                                                           |
|   Terms of use: [the line that says what changed, which comes with         |
|   terms-0002 in the list of versions]                                      |
|                                                                            |
| Privacy notice                                                             |
|   ... the short notice and its button, as in section 5.1 ...               |
|                                                                            |
| Terms of use                                                               |
|   ... the lines about the terms and their button, as in section 5.1 ...    |
|                                                                            |
| [PLACEHOLDER: the sentence that says what choosing "Accept and continue"   |
| means: that the person agrees to the terms of use, and that the privacy    |
| notice is information. To be written by a lawyer and the owner.]           |
|                                                                            |
| If you quit, nothing on this computer changes and nothing is sent. Your    |
| bookmarks, history and settings stay as they are.                          |
|                                                                            |
| [ Quit ]                                           [ Accept and continue ] |
+----------------------------------------------------------------------------+
```

The drawing shows the step after an update that brought new terms. The identifier is made up. The line in square brackets stands for the line that comes with that version in the list of versions ([FN13](#52-the-rules)). The two parts in the middle are those of section 5.1, cut short here.

| What changed | Heading, and title of the window | Under "What has changed" | The sentence on what accepting means | Buttons |
| --- | --- | --- | --- | --- |
| The terms | "The terms of use have changed" | One line for each version of the terms that matters | shown | "Quit", "Accept and continue" |
| Only the privacy notice | "The privacy notice has changed" | One line for each version of the notice that matters | left out | "Quit", "Continue" |
| Both | "The terms of use and the privacy notice have changed" | The lines of both, those of the terms first | shown | "Quit", "Accept and continue" |

The two buttons that open the full texts work as always, and keys and focus are those of step 1 ([section 10.2](#102-focus-order)). The table was produced by the model, like the drawing. The three headings, "What has changed", "Continue" and the sentence about quitting are proposals in plain words, like every string that is not legal wording. A person will lean on them when deciding whether to accept, so they go to the lawyer for a reading with the texts ([follow-up 8](#17-proposed-follow-ups)).

## 6. Step 2: the protection mode

### 6.1 What it looks like

```text
+----------------------------------------------------------------------------+
| Choose a protection mode                                       Step 2 of 2 |
| Both modes block ads and trackers, and neither sends anything about you to |
| the makers of this browser. You can change the mode later in Settings,     |
| under Privacy and protection.                                              |
|                                                                            |
| ( ) User-friendly                                                          |
|     You stay signed in to sites when you close the browser. A site shown   |
|     inside another site, such as an embedded video, cannot use its cookies |
|     to follow you from one site to the next. A page without encryption     |
|     opens, marked "Not secure".                                            |
|                                                                            |
| ( ) Privacy first                                                          |
|     Every time you close the browser, cookies and site data are deleted,   |
|     so you are signed out of every site. A site shown inside another site  |
|     cannot store cookies at all. A page without encryption opens only      |
|     after you agree.                                                       |
|     Some sites will not work properly, and some logins will not be kept.   |
|                                                                            |
| [ Compare the two modes ]                                                  |
|                                                                            |
| If you quit, nothing is saved on this computer and nothing is sent.        |
|                                                                            |
| [ Quit ]  [ Back ]                                      [ Start browsing ] |
+----------------------------------------------------------------------------+
```

`( )` is a choice that is not made; a chosen one is drawn `(o)`. When the screen opens, both are `( )`. "Back" is left out when the installer asked step 1 (FI4), since there is then no step to go back to.

### 6.2 The rules

**FM1. Two choices, with the owner's names,** "User-friendly" and "Privacy first", written exactly so here, in Settings and in [the site button's panel](ux/site-button.md#54-blocking). They form one group, named "Protection mode", of which exactly one can be chosen.

**FM2. Neither is chosen in advance.** The issue asks for a reason before one may be, and this document has none to give: whichever were chosen would be the project's guess at what a person wants, on the one question the owner decided to put to the person. A default that is already selected for the person, to sway them, is a named deceptive pattern, and it works because "people tend to go with the option that is already chosen for them".[4] Other browsers do choose: Vivaldi's first run has "Light" selected among its four levels of blocking, and Zen's has "yes" selected for its blocker (seen); Edge marks one of its three levels "(Recommended)".[20] The W3C's guide to this kind of control describes starting with nothing chosen "in order to force the user to check one of the buttons before moving past a certain point in the workflow".[2]

**FM3. The same weight, in a fixed order.** The two choices have the same size, type, colours and space. Neither carries a badge, a "recommended", a picture or a colour of its own. User-friendly stands first and Privacy first second, the order in which the owner's decision names them and in which every document of this project writes them. Whatever stands first may be chosen more often for that reason alone; nobody has measured it here, and it is a thing for #81 to look at.

**FM4. One short paragraph each, and the warning on a line of its own.** Each description is three sentences, one for each of the three settings in which the modes differ today, in the same order in both, so that the two can be read side by side. Privacy first has a fourth sentence, on its own line and in the same size and colour as the rest: "Some sites will not work properly, and some logins will not be kept." The owner's decision asks that a mode that may break sites say so in plain words; Vivaldi's first run does it with "Sites might break" and "Sites will break" (seen), Edge's settings with "a video might not play, or you might not be able to sign in",[20] and Tor Browser's manual with pages that might stop "functioning properly".[21] No sentence is longer than 25 words, which is a judgement about what can be read at a glance.

**FM5. Every sentence states a setting, and is true of the browser that shows it.** [Section 6.3](#63-each-sentence-and-its-setting) pairs each sentence with its setting. A sentence is shipped only when the browser does what it says ([FP4](#73-the-rules)); if a setting is not built in time, its sentence is taken out of both descriptions, and its row out of the comparison, and nothing is put in their place.

**FM6. The two lines above the choices** say what does not depend on the choice: both modes block ads and trackers, neither sends anything about the person to the makers, and the mode can be changed later, with the place. They stand first so that the person knows that no answer is dangerous and none is final.

**FM7. "Compare the two modes"** opens the comparison of [section 6.4](#64-the-comparison). Nobody has to open it.

**FM8. "Start browsing" with nothing chosen says what is missing.** The button is not greyed while nothing is chosen: a greyed button explains nothing and, in most toolkits, cannot be reached with the keyboard ([rule SK5 of the site button](ux/site-button.md#92-focus)). Pressed with nothing chosen, it changes nothing, and the line "Choose User-friendly or Privacy first to continue." appears above the buttons, is said to a screen reader, and focus moves to the two modes. A mistake that the program finds is named in words, at the thing that is wrong.[1] The line goes when a mode is chosen.

**FM9. "Back" keeps the choice.** Going back to step 1 and coming forward again shows the mode that was chosen. Step 1 has to be accepted again to come forward, since nothing was recorded (FR5).

**FM10. "Start browsing" with a mode chosen finishes the screen.** In this order: the profile is made and the record written (FR5, FR9); the four settings get the mode's values (FP1); the screen's window closes; the browser's window opens ([section 9](#9-from-the-screen-to-the-welcome-page)). If the record cannot be written, the screen stays, and says in a line above the buttons that the profile could not be written and where it was to be; the wording of that line belongs to whoever builds the profile, since it depends on what can go wrong there.

**FM11. The same words in Settings.** The control that switches the mode later (FC1) shows the same two names and the same two paragraphs, from the same strings.

### 6.3 Each sentence and its setting

| Setting | Sentence of User-friendly | Sentence of Privacy first |
| --- | --- | --- |
| `cookies.third_party` | A site shown inside another site, such as an embedded video, cannot use its cookies to follow you from one site to the next. | A site shown inside another site cannot store cookies at all. |
| `site_data.clear_on_close` | You stay signed in to sites when you close the browser. | Every time you close the browser, cookies and site data are deleted, so you are signed out of every site. |
| `connections.https_only` | A page without encryption opens, marked "Not secure". | A page without encryption opens only after you agree. |
| `fingerprinting.protection` | none, until there is a protection to describe (FP6) | none, until there is a protection to describe (FP6) |

Changed with #2390: `cookies.third_party` is no longer set by a mode, so the two paragraphs in Settings leave out its sentences.

The sentences are proposals in plain words. The tone of voice is the owner's; a change of words must not change what they state. Three things were weighed in writing them:

- **"You stay signed in"** and **"you are signed out"** say what a person notices. "Cookies are kept" says what the browser does, and means little to someone who does not know what a cookie is for.
- **"A site shown inside another site, such as an embedded video"** stands for "third party" ([section 2](#2-words-used-here)).
- **Neither description praises its mode.** There is no "recommended", "best", "safe" or "for experts", and no sentence about what kind of person chooses which.

### 6.4 The comparison

"Compare the two modes" replaces the step with this table, under the heading "What each mode sets", with "Back" below it:

| Setting | User-friendly | Privacy first |
| --- | --- | --- |
| Cookies of a site shown inside another site | Kept apart for each site it is shown in | Not stored and not sent |
| Cookies and site data when you close the browser | Kept | Deleted, except for sites you choose to keep |
| Pages without encryption | Opened, marked "Not secure" | Tried with encryption first; opened without it only after you agree |
| Blocking ads and trackers | On | On |
| Sent about you to the makers of this browser | Nothing | Nothing |

It is the table of section 7.1 in the words of the screen, with two rows added for what does not differ, so that a reader of the table alone does not conclude that User-friendly blocks nothing. The row for fingerprinting is not in it, because there is nothing yet to state ([FP6](#73-the-rules)). The table is a region that can hold focus and scrolls; it is read row by row.

(Changed after the specification of own requests: the first cell of the last row used to read "Sent to the makers of this browser".) Read by itself, that row said that nothing at all is sent to the makers, and that stops being so with the browser's first check for updates. The row now has the two words "about you" of the sentence above the choices, and claims what that sentence claims: of what is sent to the makers, nothing is about the person. "Nothing" stands under both modes as before. The words were proposed in [section 11.3 of the specification of own requests](own-requests.md#113-the-sentence-on-the-screen), which quotes the row as it then read, and were decided by the orchestrator ([decision 6 on #176](https://github.com/Preckster/project-sisu/issues/176#issuecomment-7610684598)). What makes the row true, and who compares it with that specification before release, is in the row of [FX5](#12-every-word-of-the-screen) for the sentence.

## 7. What each mode sets

### 7.1 What each mode sets

Every setting that either mode changes. "Leaves the computer" means: what the browser sends, to anyone, because the setting has this value, beyond what loading a page the person asked for sends in any browser. The rows were produced by the model, from the same list that gives the settings their values in its worked examples.

| Setting | What it decides | User-friendly | Privacy first | Leaves the computer in User-friendly | Leaves the computer in Privacy first |
| --- | --- | --- | --- | --- | --- |
| `cookies.third_party` | Cookies and storage of a site shown inside another site | **partitioned**: kept apart for each site it is shown in | **blocked**: not stored, and not sent | Nothing to the makers. An embedded site gets back only the cookies it set while shown inside this same site | Nothing. An embedded site gets no cookies |
| `site_data.clear_on_close` | Cookies and site data when the browser closes | **off**: kept until they run out or the person clears them | **on**: deleted for every site that is not on the list of sites to keep | Nothing to the makers. On a later visit a site gets its own cookies back, which is how it keeps a person signed in | Nothing. After the browser was closed, a site gets no cookie from before |
| `connections.https_only` | An address that begins with `http:` | **off**: loaded as it is written, and marked "Not secure" | **on**: tried with encryption first; if that fails, the browser asks before it opens the page without | Nothing to the makers. What goes to and from such a page can be read on the network on the way | Nothing. The try with encryption goes to the same host that was asked for; nothing goes out without encryption until the person agrees |
| `fingerprinting.protection` (reserved, FP6) | Protection against fingerprinting | **standard**: the protections that are not known to break sites; today there is none to turn on | **strict**: every protection the browser has; today there is none to turn on | Nothing | Nothing |

Nothing in either column goes to the makers of the browser. The two "leaves the computer" columns differ only in what sites and the network between get: in Privacy first, less.

### 7.2 The same in both modes

So that it can be seen what the choice does not touch. These are the commitments of [section 5 of the UX direction](ux-direction.md#5-the-recommended-direction) and of the roadmap, and no mode loosens one. The issue names three of them: the interface sends nothing, suggestions from the search engine are off until asked for, and there is no telemetry. They are rows 3 to 5.

| Setting | In both modes | What leaves the computer | Specified in |
| --- | --- | --- | --- |
| `blocking.enabled` | on | Nothing because of the setting: a blocked request is not sent | [The site button](ux/site-button.md#13-settings-this-specification-needs), section 13 |
| `search.engine` | Brave Search, until the person chooses another (changed with #172, January 2027) | The text of a search, to the engine that is set, when the person presses Enter | [The address field](ux/address-field.md#53-the-engine-is-a-setting), sections 5.3 and 5.5; [the search engines](ux/search-engines.md) |
| `search.suggestions` | off | Nothing until the person turns it on | [The address field](ux/address-field.md#6-the-switch-for-suggestions-from-the-search-engine), section 6 |
| The interface itself | sends nothing: opening a window, a tab, the settings or the address field causes no request | Nothing | [The UX direction](ux-direction.md#51-principles), principle 4 |
| Telemetry | there is none, and no setting for it | Nothing | The roadmap's privacy commitments |
| Crash reports | asked about after a crash, each time | Nothing, unless the person says yes to that one report | [The UX direction](ux-direction.md#512-updates-and-attention), section 5.12 |
| The mode, and the record of the first-run screen | kept in the profile | Nothing: neither is reported to anyone (FR9) | This document |
| A site's own cookies while the browser is open | kept | A site gets its own cookies back, as in any browser | Section 7.4 |
| History, bookmarks, the list of downloads | kept | Nothing | Section 7.4, and FC10 |
| Answers to permission questions | as #76 specifies | Nothing because of the mode | #76 |
| What a private window forgets | the same in both modes; the four settings of the mode apply in private windows too (FP5) | Nothing because of the mode | [The UX direction](ux-direction.md#58-private-windows), section 5.8 |
| The name the browser gives to sites | its own name and its engine's, with two words of Firefox's for compatibility (changed with #172, January 2027) | The same name in both modes | The roadmap's privacy commitments; [the user agent](user-agent.md#4-the-choice) |

Two more things are the same in both modes, and have a specification of their own: how the browser checks for updates, and how the blocker's lists are brought up to date ([the specification of own requests](own-requests.md#9-on-off-and-the-two-modes), section 9). Each has a switch in Settings, `updates.automatic` and `blocking.update_lists`; the names are proposals for #79, and a copy that someone else updates has only the second (its rule UO8). Whether a check is on in a new profile is set for each release, for each check by itself, and is the same whichever mode was chosen; until a qualified lawyer has answered that specification's question 1 in writing, a release goes out with both checks off. The mode changes nothing in them: not the switches, not their defaults, not the requests and not the timing ([its rule UO2](own-requests.md#91-the-rules)). Neither switch is one of the four settings of section 7.1, so switching the mode never touches them. What leaves the computer because of them is the three requests of [its section 3.2](own-requests.md#32-the-three-own-requests), which are the same in both modes and hold nothing about the mode. Whether a check may be on before the person has been asked is a question that specification puts to the lawyer, and it is with a qualified lawyer. A check that is off by default is asked about on the welcome page of #78, with nothing chosen, and that too is the same in both modes (its rule UO7; [FH7](#9-from-the-screen-to-the-welcome-page)). (Changed after the legal review of #176's questions: this paragraph used to say that both are on in a new profile, and that both would start off only if the lawyer's answer were no.) (Changed after the specification of own requests: this paragraph used to say that the two were still to be specified, in a document of their own, and that they must be the same in both modes. Changed after the legal review: it had been made to say where.)

### 7.3 The rules

**FP1. A mode is a stored choice that gives four settings their values.** The setting `protection.mode` holds `user-friendly` or `privacy-first`. The four settings of section 7.1 take their values from it. A person may later change one of the four by hand ([FC6](#81-the-rules)); the mode stays what it was.

**FP2. Everything else is the same in both modes** (section 7.2). A mode does not change the search engine, turn on suggestions, change what the blocker blocks, or change what a private window does.

**FP3. Nothing leaves the computer because of a mode.** Choosing, having or switching a mode causes no request. The mode is not reported to the makers, not added to any request, and not told to sites. A site can still find it out by what happens: an embedded site that gets no cookies, or a sign-in that is gone after a restart, shows which mode is on. [Section 18](#18-assumptions-and-limits) says so.

**FP4. The words wait for the engine.** Today the engine cannot carry out the value that Privacy first gives to any of the four settings, nor the partitioning that User-friendly names ([section 14](#14-what-this-needs-from-the-browsers-engine-and-the-window)). A setting is shown, and its sentence shipped (FM5), only in a build in which a test shows the behaviour ([FT6](#136-ft6-what-the-modes-do)). If only one of two values of a setting can be carried out, the setting is not offered. If so little can be carried out that the two modes would not differ, there is nothing to choose, step 2 is not shown, and the owner is told before a release.

**FP5. A mode applies to every window,** private windows included, and takes effect for every request made after it is set ([FC2](#81-the-rules)).

**FP6. Fingerprinting is reserved.** The issue asks that Privacy first turn on "whatever fingerprinting protection exists by then". Today none exists to turn on (section 14). The setting has a name and two values so that the first protection has a place to go: Privacy first turns on every protection the browser has; User-friendly turns on those not known to break sites. Until there is one, no word on the screen mentions fingerprinting. When there is one, this document gains a sentence in each description, a row in the comparison and a test, in the pull request that builds it.

**FP7. A mode sets nothing in the project's favour.** No mode changes the search engine, adds a partner's code to an address, allows any advertising or tracking that the other blocks, or turns on any sending of data.

### 7.4 Why these values

**Cookies of embedded sites: kept apart in User-friendly, refused in Privacy first.** A cookie that an embedded site can read on every site it is embedded in is how a person is followed from site to site. There are two ways to stop that. Keeping such cookies apart, one jar for each site in the address field, is Firefox's default: its Standard protection blocks known tracking cookies and says "other third-party cookies are isolated",[6] by "maintaining a separate cookie jar for each website you visit",[7] and Mozilla's expectation was that "sites should continue to work as before".[7] The embedded site still gets storage, but a separate one inside each site.[8] Refusing them altogether is stricter and breaks more: Chrome's help warns that with third-party cookies blocked "some sites that rely on them may not work as expected",[11] and Firefox's Strict protection, which blocks "All cross-site cookies", comes with the warning "You may encounter breakage on some sites".[6] That is the trade the two modes are meant to offer, so each takes one side of it. Refusing is not exotic: WebKit's makers wrote in March 2020 that Safari was the "first mainstream browser to fully block third-party cookies by default",[9] and Brave says it blocks both third-party cookies and third-party storage by default.[10] Chrome leaves the choice to the person, and Google decided in April 2025 to keep it that way.[11][12]

**Cookies and site data at close: kept in User-friendly, deleted in Privacy first.** Deleting at close means that nothing a site stored yesterday can recognise the person today, and it costs every sign-in. Chrome's help says of deleting cookies: "you may get signed out of sites that remember you".[11] Mullvad Browser works this way always, as private browsing, so that on closing "you don't have to worry about cookies and cache making you traceable";[13] its setting is ticked and cannot be changed (seen). LibreWolf lists "Delete cookies and website data on close" among its features,[14] and its list of frequent questions has "How do I stay logged into specific websites?", answered with a list of exceptions and a switch in the address bar, "Always store cookies/data for this site".[15] That question is why this document gives Privacy first a list of sites to keep from the start ([FC8](#81-the-rules)). The UX direction said before the owner's decision that "strictness that logs people out every day conflicts with 'general use'"; the two modes let the person decide which they want.

**Addresses that begin with `http:`: opened and marked in User-friendly, asked about in Privacy first.** In both modes the address field adds `https://` to a host that is typed without a scheme and never falls back by itself ([rule S8 of the address field](ux/address-field.md#51-the-rules)), and in both the words "Not secure" mark a page without encryption. The modes differ for an address that says `http:` itself, in a link, a bookmark or typed out. User-friendly loads it as written. Privacy first tries it with encryption first, and if that fails asks before going on without, which is how Firefox's HTTPS-Only Mode behaves: "you will see a Secure Site Not Available page", and an exception can hold "temporarily for a single browsing session, or permanently".[16] LibreWolf and Mullvad Browser ship with that mode on.[14][13] The page that asks, how long an answer holds, and which addresses are never asked about (those of the computer itself, at least) belong to #77, which already owns the page shown when `https:` does not answer ([follow-up 4](#17-proposed-follow-ups)). One thing here is the owner's to weigh ([section 16](#16-for-the-owner-and-for-the-lawyer), note 4): Google announced in October 2025 that Chrome would ask before the first visit to any public site without HTTPS by default from Chrome 154, in October 2026, and reported from a trial that "the median user sees fewer than one warning per week".[17] If asking costs that little, User-friendly could ask too.

**Fingerprinting: nothing yet.** The protections other browsers have are the kind that break things in ways that are hard to trace back: Mozilla's list for Firefox includes a font of the person's own choosing that "will not be used when this protection is active", pictures read back by a page with "subtle noise", and "On rare occasions, these fingerprinting protections can completely break a site in an unexpected way".[19] Firefox turns on both of its protections in private windows and in Strict.[19] Brave randomises by default,[10] and Mullvad Browser turns on Firefox's setting for resisting fingerprinting.[13] So the place for the fuller kind is Privacy first (FP6).

**Blocking the same in both.** Vivaldi's four levels and Edge's three differ in how much is blocked (seen).[20] Here both modes block the same, with the same lists, for two reasons that are judgements: "Site not working?" in [the site button's panel](ux/site-button.md#56-site-not-working) has one switch to explain, not a level; and a site that fails in one mode only would have to be looked for in two places.

**History kept in both.** Privacy first deletes what sites stored, not what the person's own browser remembers of where they have been. Mullvad Browser goes further and keeps no history: its private browsing "does not save your browsing information, such as history and cookies".[13] Not following it there is a judgement, and the owner's to overrule ([section 16](#16-for-the-owner-and-for-the-lawyer), note 2): a private window is the tool for a visit that should leave no trace, in both modes.

### 7.5 Beside the other browsers

"(seen)" means seen running on 10 December 2026 and written down in [ux/observations.md](ux/observations.md); each browser was unpacked and started, and no installer was run.

| Question | What others do | Ours |
| --- | --- | --- |
| Is a level of protection asked for at first run? | Vivaldi asks, among ten steps, with "Light" selected. Zen asks whether to block ads and trackers, with "yes" selected. The first runs of Firefox and Brave had no such step, and Mullvad Browser has no first run at all (seen). Edge has three levels in its settings, one marked "(Recommended)".[20] Tor Browser has security levels and starts on "Standard".[21] | Asked once, two modes, neither selected (FM2) |
| Does the stricter choice warn that sites may break? | Vivaldi (seen), Edge,[20] Tor Browser,[21] and Firefox for Strict[6] | Yes, on a line of its own (FM4) |
| Are terms accepted before first use? | Firefox: a box over the window, "By continuing, you agree to the Firefox Terms of Use and our Privacy Notice", with one button, "Continue", and rows to read each text (seen). Mozilla announced the terms in February 2025 and wrote that "actually asking you to acknowledge it is an important step".[22] No step of the first runs of Brave, Vivaldi or Zen asked for terms to be accepted (seen) | Yes (decision 6): two buttons drawn alike, the short notice on the screen itself, and a sentence about what quitting does (FN1, FN3, FN11) |
| What is ticked or chosen for the person on the first screens? | Firefox: sending technical and interaction data, ticked, in a closed row; the default browser, ticked. Brave: two kinds of data sharing, ticked. Vivaldi: the default browser and import, ticked (seen) | Nothing (FN5, FN12, FM2) |
| Cookies of embedded sites, by default | Firefox keeps them apart;[6][7] Safari's makers wrote in 2020 that it blocks them;[9] Brave says it blocks them;[10] Chrome lets the person choose[11][12] | Kept apart, or refused, by mode |
| Cookies deleted at close | Mullvad Browser, always;[13] LibreWolf, with exceptions for single sites[14][15] | In Privacy first, with a list of sites to keep (FC8) |
| Asking before a page without encryption | Firefox as a setting;[16] LibreWolf and Mullvad Browser turned on;[14][13] Chrome as a setting on the day this was written, by its help page,[18] with a default announced for October 2026 that was not checked in a running Chrome[17] | In Privacy first |

## 8. Changing the mode later

### 8.1 The rules

**FC1. Where.** In Settings, under Privacy and protection (#79), as the first control of that category: the same two names and the same two paragraphs as on the screen (FM11), as a group of which one is chosen. It is the place that "Change mode" in [the site button's panel](ux/site-button.md#54-blocking) opens. Under it stand the four settings of section 7.1 with their present values (FC6), and under those the list of sites to keep (FC8).

**FC2. Switching gives the four settings the new mode's values,** at once, in every window. A request made after the switch follows the new mode.

**FC3. Nothing is deleted at the switch.** Not in either direction, and whatever was changed by hand. Deleting happens at one time only, when the browser closes, and only if the mode then in force says so. A person who switches to Privacy first by mistake can switch back, and has lost nothing.

**FC4. Switching to Privacy first asks first,** inside the settings page, in the way of the question in [rule SD3 of the site button](ux/site-button.md#57-the-sites-data):

```text
 Switch to Privacy first?
 Nothing is deleted now. When you next close the browser, cookies
 and site data of every site are deleted, and you are signed out of
 every site. To stay signed in to a site, add it to "Sites to keep"
 before you close the browser.
                                [ Cancel ]   [ Switch to Privacy first ]
```

The switch itself deletes nothing, but it sets a deletion going that the person may not expect, and a control that leads to one says so before it is used.[1][5] Focus starts on "Cancel", the answer that changes nothing,[3] and Escape is "Cancel". Switching to User-friendly deletes nothing now or later, so it asks nothing and takes effect when it is made; a line under the control then says "User-friendly is on. Cookies and site data are kept when you close the browser." The words of the question, of this line and of the line in FC5 are proposals for #79, which owns the settings page; they are not among the strings of section 12.

**FC5. No page is reloaded.** Open pages go on as they were loaded; what they ask for after the switch follows the new mode. A line under the control says: "Pages that are open follow the new mode fully after they are reloaded." In Firefox a change of the protection level is applied with a button, which Mozilla's help page shows as one that reloads all tabs.[6] This document does not reload by itself, because a reload can lose what a person has typed into a page ([section 7.2 of the site button](ux/site-button.md#72-why-it-reloads-at-once-and-what-that-risks) names the risk); whether to offer such a button is for #79.

**FC6. A setting changed by hand is marked, and a switch puts it back.** Each of the four settings can be changed alone, under the mode. One that differs from the mode's value is marked "Changed by you", with a button "Put back" that returns it to the mode's value. Switching the mode gives all four the new mode's values (FC2), so that after a switch the browser does what the paragraph the person has just read says. When that undoes a change the person made by hand, the switch asks first, in either direction, and names the settings that will be put back.

**FC7. The line in the site button's panel.** When at least one of the four settings differs from the mode's value, the line "Protection mode: Privacy first" would be untrue by omission. The proposal is "Protection mode: Privacy first, with your changes". That line's words belong to the site button's specification, so this is [follow-up 3](#17-proposed-follow-ups), and until it is taken up the line stays as it is.

**FC8. A list of sites to keep.** The setting `site_data.keep_for_sites` is a list of site names, empty at first. While `site_data.clear_on_close` is on, the cookies and site data of a site on the list are not deleted at close. The list keeps a site's own data, not that of the sites shown inside it. It is edited in Settings, under the four settings; the proposal for the panel is a switch in its section about the site's data, shown in Privacy first only, as LibreWolf has in its address bar[15] (follow-up 3). The list is kept when the person switches to User-friendly, where it does nothing, so that it is there if they switch back.

**FC9. "When the browser closes" means when the program ends,** however it ends. The deletion is done as the last window closes. If the program ended without doing it (a crash, a power cut, the process killed), it is done at the next start, before any page is loaded and before any request is made. Tabs that the browser brings back after a crash therefore come back signed out. One start waits longer (changed after the legal review): while step 1 is shown again nothing in the profile is changed ([FR11](#31-the-rules)), so a deletion that is owed is done when that step is finished, still before any page is loaded and before any request is made. If the person quits at that step, the deletion stays owed. Private windows are not affected: what they store goes when the last private window closes, in both modes.

**FC10. What is deleted and what is not.** Deleted, for every site not on the list: its cookies, the storage its pages can write to, the cached copies of its files, and a user name and password that the browser remembers for it from a sign-in box that the browser itself draws. Not deleted: history, bookmarks, the list of downloads, the answers to permission questions, the list of sites where blocking is off, and the list of sites to keep. These are the person's records, not the site's, by the same line that [rule SD2 of the site button](ux/site-button.md#57-the-sites-data) draws.

**FC11. Switching sends nothing,** and is reported to nobody (FP3).

### 8.2 The settings page

```text
 Protection mode
 ( ) User-friendly
     You stay signed in to sites when you close the browser. ...
 (o) Privacy first
     Every time you close the browser, cookies and site data are ...
     Some sites will not work properly, and some logins will not ...

 The four settings of this mode
   Cookies of a site shown inside another site       Not stored and not sent
   Cookies and site data when you close the browser  Kept
                                         Changed by you   [ Put back ]
   Pages without encryption                           Tried with encryption ...

 Sites to keep
   example.org                                                   [ Remove ]
   [ Add a site ]
```

This drawing shows what FC1, FC6 and FC8 need on the page, with a made-up state: Privacy first, with deleting at close turned off by hand. The names of the modes, their paragraphs and the rows of the three settings are the strings of section 12, cut short here with dots. "The four settings of this mode", "Changed by you", "Put back", "Sites to keep", "Add a site" and "Remove" are stand-ins: the page itself, its other words, and how a setting is changed are #79's.

### 8.3 Switching, worked

| # | Before | Switched to | Asks first | Deleted at the switch | Pages reloaded | Settings afterwards | At the next close |
| --- | --- | --- | --- | --- | --- | --- | --- |
| 1 | User-friendly, nothing changed by hand | Privacy first | yes: it leads to deleting at the next close | nothing | no page | `cookies.third_party` blocked, `site_data.clear_on_close` on, `connections.https_only` on | Cookies and site data of every site not on the list to keep are deleted |
| 2 | Privacy first, nothing changed by hand | User-friendly | no | nothing | no page | `cookies.third_party` partitioned, `site_data.clear_on_close` off, `connections.https_only` off | Nothing is deleted |
| 3 | Privacy first, with deleting at close turned off by hand | User-friendly | yes: it puts back a setting the person changed | nothing | no page | `cookies.third_party` partitioned, `site_data.clear_on_close` off, `connections.https_only` off | Nothing is deleted |
| 4 | User-friendly, with `connections.https_only` turned on by hand | Privacy first | yes: it leads to deleting at the next close, and it puts back a setting the person changed | nothing | no page | `cookies.third_party` blocked, `site_data.clear_on_close` on, `connections.https_only` on | Cookies and site data of every site not on the list to keep are deleted |
| 5 | User-friendly, with `connections.https_only` turned on by hand and put back since | Privacy first | yes: it leads to deleting at the next close | nothing | no page | `cookies.third_party` blocked, `site_data.clear_on_close` on, `connections.https_only` on | Cookies and site data of every site not on the list to keep are deleted |

Row 2 is the switch that asks nothing (FC4). Rows 3 and 4 are FC6. In row 5 the setting was changed and put back before the switch, so nothing of the person's is undone and only the question of FC4 is asked.

### 8.4 Closing, worked

Three made-up sites have stored something. `tracker.example` was shown inside a page of `example.org` and stored an identifier there.

| # | The browser is in | `example.org`: a sign-in | `example.net`: a basket | `tracker.example`: an identifier, set while shown inside example.org |
| --- | --- | --- | --- | --- |
| 1 | User-friendly | kept | kept | kept |
| 2 | Privacy first, nothing on the list of sites to keep | deleted | deleted | deleted |
| 3 | Privacy first, `example.org` on the list | kept | deleted | deleted |
| 4 | Privacy first, with deleting at close turned off by hand | kept | kept | kept |
| 5 | User-friendly, switched to Privacy first an hour ago, `example.net` on the list | deleted | kept | deleted |

Row 3 shows the last sentence of FC8: keeping `example.org` does not keep what `tracker.example` stored while shown inside it. Row 5 is FC3 and FC4 together: the sign-in at `example.org` survived the switch and goes at the next close, which is what the question said.

## 9. From the screen to the welcome page

The welcome page is #78's. [Section 5.13 of the UX direction](ux-direction.md#513-first-run) says what is on it: four sentences on what the browser does without being asked, and two optional things, none chosen in advance: bringing bookmarks in from a file, and making this the default browser. (Changed after the legal review of #176's questions: the page also holds the question about the browser's own checks, FH7.) These rules say how the screen leads to it.

**FH1. The welcome page comes after the screen, in the browser's first window.** When the screen is finished (FM10), or when the installer asked both steps (FI2), the browser's ordinary window opens with the welcome page in its first tab. It never opens before the screen, beside it or inside it.

**FH2. Once.** The welcome page opens on the start that finished the screen, or that took the installer's hand-over, and on no later start (row 10 of section 3.3), not after step 1 shown again either ([FR11](#31-the-rules)). What happens if the person closes it at once is #78's; this document asks only that it does not come back.

**FH3. An address the browser was started with opens in a second tab, in front.** The person asked for that page, so it is the one they see; the welcome page is the first tab, behind it. This is a judgement, and #78 may put it the other way round (run 12 of section 10.3).

**FH4. The welcome page does not ask again.** The terms are accepted and the mode is chosen. The welcome page does not show the terms, does not offer the modes, has no choice of search engine (decision 2; [the screen has one](#changed-for-the-choice-of-the-search-engine)), and does not mention donations (decision 4). It may say in one sentence which mode is on and where it is changed; whether it does is #78's ([follow-up 2](#17-proposed-follow-ups)).

**FH5. The screen does not ask what the welcome page asks.** Bringing bookmarks in and becoming the default browser are not on the screen (FN12). The line between the two is: the screen holds what must be answered before the browser can be used at all; the welcome page holds what is offered once and can be ignored.

**FH6. Two of the welcome page's four sentences are already said at step 2:** that the browser blocks ads and trackers, and that it sends nothing about the person to its makers (FM6). Whether the welcome page repeats them for a person who has just read them, and how it words them for a person whose installer asked the questions days ago, is #78's. (Changed after the legal review of #176's questions.) In a build that makes own requests, the second of them is not used alone on the welcome page. [Rule UN5 of the specification of own requests](own-requests.md#112-the-rules) says what has to stand beside it: the two facts that requests of the browser's own go to its makers' server and that the server sees the address they come from, stated on the page, or the full privacy notice one press away. Where the page shows the question of FH7, the notes under its switches state both for the checks that it shows. For a check that is on by default, and so is not shown, the page still owes what that rule names.

**FH7. A check that is off by default is asked about on the welcome page.** (Changed after the legal review of #176's questions: a new rule.) The browser's two own checks, for updates and for newer blocking lists, each have a switch in Settings and a default that is set for each release. Until a qualified lawyer has answered question 1 of the specification of own requests in writing, both are off ([its rule UO2](own-requests.md#91-the-rules)). For each check that is off by default, the welcome page shows its switch as it stands in Settings: off, with its note under it. The person may turn it on or leave the page, and nothing is sent at that moment either way. [Its rule UO7](own-requests.md#91-the-rules) has the conditions, [its section 10.4](own-requests.md#104-the-question-on-the-welcome-page) a drawing, and the words of the switches are its strings. This keeps to FH4 and FH5: it is not one of the questions of the screen, it is offered once, and it can be ignored. It stands on the welcome page and not on the screen because step 1 asks nothing else (FN12), and step 2 is the choice of the mode, which changes nothing in the checks ([section 7.2](#72-the-same-in-both-modes)). Where the browser was started with an address, the welcome page is behind the page that was asked for (FH3), and a person may close it without having seen the question; that specification's follow-ups 19 and 23 name the case, and #78 may put the welcome page in front while it holds a question.

## 10. Keyboard, pointer and focus

Screen-reader support does not gate the first release (decision 5). Use from the keyboard alone does: a person who cannot use this screen cannot use the browser at all, since there is no way round it.

### 10.1 Keys

| Key | Where | What it does |
| --- | --- | --- |
| Tab, Shift+Tab | Anywhere | Move focus to the next or the previous control of the view, in the order of [section 10.2](#102-focus-order). After the last comes the first. |
| Enter, Space | On a button | Press it. |
| Enter | Anywhere else | Nothing. No button is the default (FL3). |
| Space | On a mode | Choose it. |
| Down, Right | On a mode | Move to the other mode and choose it. From the second, to the first. |
| Up, Left | On a mode | The same, the other way. |
| Up, Down, Page Up, Page Down, Home, End | In a full text, or in the comparison | Scroll. |
| Ctrl+A, Ctrl+C | In a full text | Select all of it; copy what is selected. |
| Escape | In a full text or the comparison | "Back". |
| Escape | On step 1 or step 2 | Nothing. It neither quits nor accepts. |
| The system's key for closing a window (Alt+F4 on Windows) | Anywhere | "Quit" (FN10). |

The keys on a mode are those of the W3C's pattern for a group of which one is chosen: Space "checks the focused radio button if it is not already checked", and an arrow key moves to the next and checks it.[2] Choosing by moving is safe here, because a choice counts for nothing until "Start browsing" is pressed.

### 10.2 Focus order

**FK1. Everything on the screen can be done from the keyboard,**[1] with the keys of section 10.1 and no others. No step needs a pointer, two keys at once, or a key held down.

**FK2. A view opens with focus on its heading.** The heading is not a control, but it can hold focus. It is where reading starts, and from it neither answer is one key press away. The W3C's guidance for a panel with content to read first is to focus "a static element at the start of the content".[3] One press of Tab reaches the first control.

**FK3. Tab follows the order on the screen:** top to bottom, and left to right within a row.[1] The heading is not in the round. The table below was produced by the model, which fails if the order differs from the order in which the controls stand, if Tab does not come round to the first, or if Shift+Tab is not the same order backwards.

| View | Focus when it opens | Tab goes to, in this order | Then | Escape |
| --- | --- | --- | --- | --- |
| Step 1 | the heading | "Read the full privacy notice", "Read the full terms of use", "Quit", "Accept and continue" | "Read the full privacy notice" again | does nothing |
| The full privacy notice | the heading | the text, "Copy address", "Back" | the text again | back to step 1, with focus on "Read the full privacy notice" |
| The full terms | the heading | the text, "Copy address", "Back" | the text again | back to step 1, with focus on "Read the full terms of use" |
| Step 2 | the heading | the two modes, "Compare the two modes", "Quit", "Back", "Start browsing" | the two modes again | does nothing |
| The comparison | the heading | the table, "Back" | the table again | back to step 2, with focus on "Compare the two modes" |
| Step 1, shown again because the terms changed | the heading | "Read the full privacy notice", "Read the full terms of use", "Quit", "Accept and continue" | "Read the full privacy notice" again | does nothing |
| Step 1, shown again because only the privacy notice changed | the heading | "Read the full privacy notice", "Read the full terms of use", "Quit", "Continue" | "Read the full privacy notice" again | does nothing |

"The two modes" are one stop for Tab, as the pattern has it: focus goes to the chosen mode, or to the first if none is chosen,[2] and the arrow keys move between the two. When the installer asked step 1, step 2 has no "Back" and the order is otherwise the same. The last two rows are step 1 shown again (FR11): the same four stops, with "Continue" in the place of "Accept and continue" when only the notice changed.

**FK4. "Back" returns focus to where the person came from:** from a full text to the button that opened it, and from the comparison to "Compare the two modes".[3] Going from one step to the other is a new view, and focus is on its heading.

**FK5. Focus never leaves the window and is never lost.** Tab goes round inside the view. There is no trap, because "Quit" is in every round of a step, "Back" in every round of a view opened from one, and the system's key for closing the window works everywhere.[1]

**FK6. Focus is always visible:**[1] a ring on the control or the heading that has it, and on the chosen or the first mode when the group has it.

**FK7. Nothing acts on focus alone.** Moving focus to a button does not press it, and moving focus to the group of modes does not choose one; an arrow key does.

**FK8. All of this rests on focus that the interface keeps for itself.** In the toolkit as published, only text fields can hold the keyboard; [the route for screen readers](accessibility-route.md#52-what-iced-does-not-give-us) found this, and counts keyboard focus for every control as a piece of work that is owed with or without a screen reader. This screen needs it for buttons, for a group of two choices, for a heading and for a region of text that scrolls.

**Pointer.** Every control is at least 24 by 24 logical pixels and preferably 32.[1] A click anywhere on a mode's name or its paragraph chooses that mode. A click outside the controls does nothing.

### 10.3 The screen from the keyboard, worked

Rows 1 to 14 start from a new profile and the screen just opened, with focus on the heading of step 1. Rows 15 to 18, added after the legal review, start from a profile whose record is that of row 9, in a later version of the browser that shows step 1 again ([FR11](#31-the-rules)). Each row gives the keys in the order pressed. "Close" stands for the system's key for closing the window. The dates and the identifiers are made up. Produced by the model, which fails if a run ends somewhere else than was meant, if a run that did not reach the end wrote anything, if any run sent anything, or if a run of step 1 shown again changed anything in the record but its new, last entry.

| # | The person | Keys | Ends | Written to the profile | Sent | Opened |
| --- | --- | --- | --- | --- | --- | --- |
| 1 | Presses Enter as soon as the screen opens | Enter | Still on step 1 | nothing | nothing | nothing |
| 2 | Presses Escape at step 1 | Escape | Still on step 1 | nothing | nothing | nothing |
| 3 | Quits at step 1 | Tab, Tab, Tab, Enter | The program has ended | nothing | nothing | nothing |
| 4 | Closes the window at step 1 | Close | The program has ended | nothing | nothing | nothing |
| 5 | Reads the full terms, comes back with Escape, quits | Tab, Tab, Enter, Tab, Escape, Tab, Enter | The program has ended | nothing | nothing | nothing |
| 6 | Accepts, then quits at step 2 | Tab, Tab, Tab, Tab, Enter, Tab, Tab, Tab, Enter | The program has ended | nothing | nothing | nothing |
| 7 | Accepts, chooses Privacy first, then closes the window | Tab, Tab, Tab, Tab, Enter, Tab, Down, Close | The program has ended | nothing | nothing | nothing |
| 8 | Accepts, and presses "Start browsing" with nothing chosen | Tab, Tab, Tab, Tab, Enter, Shift+Tab, Enter | Still on step 2; the message "Choose User-friendly or Privacy first to continue."; focus on the two modes | nothing | nothing | nothing |
| 9 | Accepts, chooses User-friendly with Space, starts | Tab, Tab, Tab, Tab, Enter, Tab, Space, Tab, Tab, Tab, Tab, Enter | The browser's window is open | the record: mode user-friendly; accepted terms-0001, shown privacy-0001, 2026-12-10 | nothing | the welcome page |
| 10 | Accepts, chooses Privacy first with the Down key, starts | Tab, Tab, Tab, Tab, Enter, Tab, Down, Shift+Tab, Enter | The browser's window is open | the record: mode privacy-first; accepted terms-0001, shown privacy-0001, 2026-12-10 | nothing | the welcome page |
| 11 | Accepts, chooses Privacy first, goes back to step 1, accepts again, starts | Tab, Tab, Tab, Tab, Enter, Tab, Down, Tab, Tab, Tab, Enter, Tab, Tab, Tab, Tab, Enter, Shift+Tab, Enter | The browser's window is open | the record: mode privacy-first; accepted terms-0001, shown privacy-0001, 2026-12-10 | nothing | the welcome page |
| 12 | Was started with an address, and finishes | Tab, Tab, Tab, Tab, Enter, Tab, Space, Shift+Tab, Enter | The browser's window is open | the record: mode user-friendly; accepted terms-0001, shown privacy-0001, 2026-12-10 | nothing | the welcome page, then `https://example.org/guide/start` |
| 13 | Was started with an address, and quits | Tab, Tab, Tab, Enter | The program has ended | nothing | nothing | nothing |
| 14 | The installer asked for the mode only; accepts | Tab, Tab, Tab, Tab, Enter | The browser's window is open | the record: mode privacy-first; accepted terms-0001, shown privacy-0001, 2026-12-10 | nothing | the welcome page |
| 15 | Step 1 is shown again because the terms changed; accepts | Tab, Tab, Tab, Tab, Enter | The browser's window is open | one more entry in the record: accepted terms-0002, shown privacy-0001, 2027-03-01 | nothing | what an ordinary start opens |
| 16 | Step 1 is shown again because the terms changed; quits | Tab, Tab, Tab, Enter | The program has ended | nothing | nothing | nothing |
| 17 | Step 1 is shown again because only the privacy notice changed; continues | Tab, Tab, Tab, Tab, Enter | The browser's window is open | one more entry in the record: shown privacy-0002, 2027-03-01 | nothing | what an ordinary start opens |
| 18 | Step 1 is shown again, and the browser was started with an address; closes the window | Close | The program has ended | nothing | nothing | nothing |

Rows 1 and 2 are FL3 and the Escape row of section 10.1: neither key does anything when the screen opens. Rows 6 and 7 are FR5: accepting and then quitting writes nothing. Row 8 is FM8. Row 11 is FM9. Row 14 is a start in which the installer handed over a mode and step 1 still had to be asked (row 5 of section 3.3). Rows 15 to 18 are FR11: finishing the step adds one entry and changes nothing else, and quitting or closing the window leaves the record as it was. In row 17 nothing is accepted, and the entry says only which notice was shown.

## 11. What a screen reader is given

Screen-reader support does not gate the first release (decision 5), and the route by which the interface reaches a screen reader is [its own document](accessibility-route.md). This section says what that route will need from the screen, so that the screen is built with it in mind. The types are named as the AccessKit library names them; each of those below is in its list.[24]

| Part | Type | Name | Description |
| --- | --- | --- | --- |
| The window | `Window` | "Before you start" and the application's name; at step 1 shown again, the heading of that step and the application's name | |
| The heading of a view | `Heading` | Its text | On a step: "Step 1 of 2", or "Step 2 of 2". At step 1 shown again: the lines under "What has changed" |
| "Quit" | `Button` | Quit | "If you quit, nothing is saved on this computer and nothing is sent." At step 1 shown again, the sentence of FR11 in its place |
| "Accept and continue" | `Button` | Accept and continue | The string `s1_accept_meaning`, whatever its approved text is: the sentence that says that the person agrees to the terms of use, and that the privacy notice is information. A placeholder today (changed after the legal review) |
| "Continue", at step 1 shown again when only the notice changed | `Button` | Continue | The lines under "What has changed" |
| "Read the full privacy notice", "Read the full terms of use", "Compare the two modes", "Back", "Copy address", "Start browsing" | `Button` | The words that are drawn | |
| The two modes | `RadioGroup` | Protection mode | The two lines above the choices |
| Each mode | `RadioButton`, with whether it is chosen | User-friendly; Privacy first | Its paragraph, the warning included |
| "Choose User-friendly or Privacy first to continue." | `Alert` | | Said when it appears |
| "Address copied." | `Status` | | Said without moving focus |

**FA1. Nothing a person needs is in text alone that Tab passes over.** In an application, text that is not a control is skipped by the Tab key ([rule SA5 of the site button](ux/site-button.md#10-what-a-screen-reader-announces)). So each such sentence is also the description of the control it is about, as in the table, and the short notice and the lines about the terms are read when step 1 opens, since focus is on its heading.

**FA2. Every name is the text that is drawn,**[1] so that a person who speaks to the computer can say what they see.

**FA3. The message of FM8 is found by the program and is words,**[1] and focus goes to the group it is about.

None of this has been heard through a screen reader, and whether one reads a description when focus arrives is not known ([the site button's specification](ux/site-button.md#10-what-a-screen-reader-announces) has the same open point). If it does not, the sentence about quitting has to move into the name of "Quit", which FA2 argues against; that is a thing to listen for in the test by hand of the route for screen readers.

## 12. Every word of the screen

**FX1. All of it is in the one text module** that [item 14 of section 8 of the UX direction](ux-direction.md#8-what-the-minimal-window-of-55-should-already-respect) asks for (`strings.rs` in the window as it is today), under the names below. The installer's steps (FI1) and the settings (FM11) use the same strings.

**FX2. English only** (decision 7). No other language is planned for the first release, and there is no language setting. Keeping the text in one module keeps a translation possible later; the legal texts would then need more than a translation, which is the lawyer's matter.

**FX3. No name, except the company's in the legal texts.** (Changed after the legal review: this rule used to forbid every name in every string.) No string holds the name of a product or of a project; the screen says "this browser" and "the makers of this browser". The strings that are legal wording (FN9) are the exception, for one name: they name the company that publishes the browser, wherever their writers need it, and the two full texts also give its registered details and an address to write to. Which details those are is for the writers of the texts, and the owner supplies them. No other string holds the company's name. The application's name appears once, in the window's title, from its one constant.

**FX4. No mention of donations** in any string, description or message (decision 4).

**FX5. Each claim on the screen is true, and it is known what makes it so:**

| The screen says | True because | Checked by |
| --- | --- | --- |
| "If you quit, nothing is saved on this computer and nothing is sent." | FR2, FR5. In the installer: FI1 and FI5 (changed after the legal review) | FT2; in the installer, a test of its own when there is an installer |
| "If you quit, nothing on this computer changes and nothing is sent. Your bookmarks, history and settings stay as they are." | FR11 | FT2 and FT11 |
| "Both modes block ads and trackers" | `blocking.enabled` is on in both (section 7.2). It needs the blocker, which the roadmap builds in phase 2 | [Test ST3 of the site button](ux/site-button.md#113-st3-the-count-the-switch-and-the-reload-in-the-window), run once in each mode |
| "neither sends anything about you to the makers of this browser" | No telemetry; a crash report only on a yes. Something is sent to the makers all the same: by [the specification of own requests](own-requests.md#32-the-three-own-requests), three requests of the browser's own go to their host, about once a day while a check is on (changed after the legal review of #176's questions: the last five words are new). The sentence does not claim that nothing is sent. It claims that nothing that is sent is about the person, and that is so if the browser is built to that specification: no request holds anything about the person, the computer or the profile, nothing is kept that could mark the copy, and only the download of a newer version shows which kind of computer it is for (its facts N3, N4 and N7). The sentence is silent on two things: the host sees the internet address that a request comes from, and the time (N5), and the makers can count requests (N8). [Section 11.3 of that specification](own-requests.md#113-the-sentence-on-the-screen) goes through the sentence part by part. The last row of the comparison ([section 6.4](#64-the-comparison)) makes the same claim in the same words, and stands or falls with the sentence. (Changed after the specification of own requests: this row used to say that update checks and the updating of the lists were not specified yet, and that the sentence is not shipped before their specification exists and the two have been compared. The specification exists; the comparison is still owed before release. Changed after the legal review: before that the row said only that the sentence has to be looked at again) | Against the table of section 11.3 of that specification and the facts of its section 11.1, by the owner and the lawyer before release, when they compare the notice in the way [its section 11.4](own-requests.md#114-how-the-comparison-is-made) sets out; and by its tests UT1 to UT5, which have to pass in any build that makes such requests before the sentence is shipped in it ([its rule UN2](own-requests.md#112-the-rules)). Whether the sentence and the row may stand as they are beside a daily request is its question 3 for the lawyer (changed after the legal review of #176's questions: that question has been through the review, and what follows from it is its rules UN4 and UN5; the reading by the owner and the lawyer before release stands) |
| "You can change the mode later in Settings, under Privacy and protection." | FC1 | FT7 |
| The six sentences of the two descriptions | Section 6.3 | FT6 |
| "Some sites will not work properly, and some logins will not be kept." | Embedded sites get no cookies; cookies are deleted at close | FT6 |

**FX6. The three short strings take the approved drafts.** (Changed after the legal review: a new rule.) `s1_privacy_short`, `s1_terms_short` and `s1_accept_meaning` have been drafted (#172). When a lawyer and the owner have approved the drafts, the three strings take those texts as they are, with nothing shortened or reworded on the way, and together with the two full texts: `s1_privacy_short` under the identifier of the notice, and `s1_terms_short` and `s1_accept_meaning` under that of the terms (FN8). That the sentence about accepting is counted with the terms is a judgement. Until then the placeholders below stay, and each says what belongs in its place.

The table of every string, printed by the model from the list it uses for the drawings:

| Name | Text | Where |
| --- | --- | --- |
| `window_title` | Before you start | The title of the window, followed by the application's name, which comes from the one constant that holds it |
| `step` | Step {n} of {total} | Top right of both steps; left out when the installer has answered one step, and at step 1 shown again |
| `s1_heading` | Before you start | Step 1, heading |
| `s1_privacy_heading` | Privacy notice | Step 1, heading of the first part |
| `s1_privacy_short` | [PLACEHOLDER: the short privacy notice, about nine lines of plain sentences. To be written by a lawyer and the owner.] | Step 1, the short notice |
| `s1_read_privacy` | Read the full privacy notice | Step 1, button |
| `s1_terms_heading` | Terms of use | Step 1, heading of the second part |
| `s1_terms_short` | [PLACEHOLDER: a few lines that say what the terms of use are. To be written by a lawyer and the owner.] | Step 1, under that heading |
| `s1_read_terms` | Read the full terms of use | Step 1, button |
| `s1_accept_meaning` | [PLACEHOLDER: the sentence that says what choosing "Accept and continue" means: that the person agrees to the terms of use, and that the privacy notice is information. To be written by a lawyer and the owner.] | Step 1, above the buttons |
| `quit_note` | If you quit, nothing is saved on this computer and nothing is sent. | Both steps, above the buttons |
| `quit` | Quit | Both steps, button |
| `accept` | Accept and continue | Step 1, button |
| `back` | Back | Step 2, and every view opened from a step, button |
| `full_privacy_heading` | Privacy notice | The full privacy notice, heading |
| `full_privacy_text` | [PLACEHOLDER: the full privacy notice. To be written by a lawyer and the owner.] | The full privacy notice, the text |
| `full_terms_heading` | Terms of use | The full terms, heading |
| `full_terms_text` | [PLACEHOLDER: the full terms of use. To be written by a lawyer and the owner.] | The full terms, the text |
| `full_version` | Version: {id} | Both full texts, under the heading |
| `full_address` | This text is also at {address} | Both full texts, under the text |
| `copy_address` | Copy address | Both full texts, button |
| `address_copied` | Address copied. | Both full texts, said after the button is pressed |
| `again_heading_terms` | The terms of use have changed | Step 1 shown again (FR11), heading and title of the window, when the terms changed |
| `again_heading_privacy` | The privacy notice has changed | Step 1 shown again, heading and title of the window, when only the privacy notice changed |
| `again_heading_both` | The terms of use and the privacy notice have changed | Step 1 shown again, heading and title of the window, when both changed |
| `again_what` | What has changed | Step 1 shown again, above the lines that say what changed |
| `quit_note_again` | If you quit, nothing on this computer changes and nothing is sent. Your bookmarks, history and settings stay as they are. | Step 1 shown again, above the buttons, in the place of `quit_note` |
| `continue` | Continue | Step 1 shown again, button, in the place of `accept` when only the privacy notice changed |
| `s2_heading` | Choose a protection mode | Step 2, heading |
| `s2_intro` | Both modes block ads and trackers, and neither sends anything about you to the makers of this browser. You can change the mode later in Settings, under Privacy and protection. | Step 2, under the heading |
| `mode_group` | Protection mode | Step 2, the name of the group of two choices |
| `mode_uf` | User-friendly | Step 2, first choice |
| `uf_1` | You stay signed in to sites when you close the browser. | Step 2, first choice, sentence 1 |
| `uf_2` | A site shown inside another site, such as an embedded video, cannot use its cookies to follow you from one site to the next. | Step 2, first choice, sentence 2 |
| `uf_3` | A page without encryption opens, marked "Not secure". | Step 2, first choice, sentence 3 |
| `mode_pf` | Privacy first | Step 2, second choice |
| `pf_1` | Every time you close the browser, cookies and site data are deleted, so you are signed out of every site. | Step 2, second choice, sentence 1 |
| `pf_2` | A site shown inside another site cannot store cookies at all. | Step 2, second choice, sentence 2 |
| `pf_3` | A page without encryption opens only after you agree. | Step 2, second choice, sentence 3 |
| `pf_warning` | Some sites will not work properly, and some logins will not be kept. | Step 2, second choice, on a line of its own |
| `compare` | Compare the two modes | Step 2, button |
| `start` | Start browsing | Step 2, button |
| `no_choice` | Choose User-friendly or Privacy first to continue. | Step 2, shown and said when "Start browsing" is pressed with nothing chosen |
| `cmp_heading` | What each mode sets | The comparison, heading |
| `cmp_col_what` | Setting | The comparison, first column; the other two columns are headed by the names of the modes |
| `cmp_embedded` | Cookies of a site shown inside another site | The comparison, row 1 |
| `cmp_embedded_uf` | Kept apart for each site it is shown in | The comparison, row 1 |
| `cmp_embedded_pf` | Not stored and not sent | The comparison, row 1 |
| `cmp_close` | Cookies and site data when you close the browser | The comparison, row 2 |
| `cmp_close_uf` | Kept | The comparison, row 2 |
| `cmp_close_pf` | Deleted, except for sites you choose to keep | The comparison, row 2 |
| `cmp_http` | Pages without encryption | The comparison, row 3 |
| `cmp_http_uf` | Opened, marked "Not secure" | The comparison, row 3 |
| `cmp_http_pf` | Tried with encryption first; opened without it only after you agree | The comparison, row 3 |
| `cmp_blocking` | Blocking ads and trackers | The comparison, row 4 |
| `cmp_blocking_both` | On | The comparison, row 4, both modes |
| `cmp_makers` | Sent about you to the makers of this browser | The comparison, row 5 |
| `cmp_makers_both` | Nothing | The comparison, row 5, both modes |

The braces mark a place for a value. Fifty-eight strings, five of them placeholders. Six were added after the legal review, for step 1 shown again: the four whose names begin with `again_`, `quit_note_again` and `continue`. The three short placeholders now say more exactly what belongs in their place. One string was reworded after the specification of own requests: `cmp_makers`, which used to read "Sent to the makers of this browser" ([section 6.4](#64-the-comparison)). The model fails if a string mentions donations, if a string holds the name of the product or of the project, if a string that is not legal wording holds the company's name, or if legal wording is without the mark. Since that rewording it also fails if `cmp_makers` or `s2_intro` is without the words "about you to the makers of this browser".

## 13. Tests

### 13.1 FT1: the tables of this document as unit tests

Every row of [section 3.3](#33-worked-starts) is a test of the function that decides which steps a start shows. Every row of [section 10.3](#103-the-screen-from-the-keyboard-worked) is a test of the screen's own logic, fed the keys of the row, with a profile that records what was written. The rows of [section 10.2](#102-focus-order) are tests of the order of focus. The rows of [section 7.1](#71-what-each-mode-sets) are tests of the values each mode gives. The rows of [sections 8.3](#83-switching-worked) and [8.4](#84-closing-worked) are tests of switching and of what a close deletes. The tables are the test data; a row that the real code decides differently is a finding, and either the rule or the table is corrected in this document in the same pull request as the code.

### 13.2 FT2: nothing written, nothing sent

The method of [test T1 of the address field](ux/address-field.md#91-t1-typing-with-default-settings-causes-no-network-request): the program is watched from outside. It is started with a profile folder that does not exist, on a machine with a network. A script goes to step 2, opens both full texts and the comparison, copies an address, goes back to step 1, and quits. Afterwards the profile folder must not exist, no other file may have been made or changed by the program, and the log must show no network connection. The control is a second run that finishes the screen: the profile folder exists and holds the record. The same run is watched on after the screen is finished, while the browser's window stands open on the welcome page; the paragraphs under this one say until when, and what must be seen. The same is done for step 1 shown again (FR11): the program is started with a finished profile and a list of versions that brings the step back, and is quit there. Afterwards every file of the profile must be as it was, byte for byte, and the log must show no network connection.

**How long the second run is watched, and what it must show.** (Changed after the specification of own requests: this test used to say only that what the browser sends once its window is open on the welcome page "should be nothing", and not for how long it is watched. Of a browser that checks for updates that is true only for a time, and a watcher who is not told for how long would report the first check as a fault.) From the moment the screen is finished the script touches nothing: it changes no setting, does not press "Check now" and opens no page, and the computer is kept awake. The times are counted from that moment, by the clock that the browser reads. Whichever mode the script chose, the same must be seen, since the mode changes nothing here ([rule UO2 of that specification](own-requests.md#91-the-rules)).

| The build | Before 10 minutes have passed | After that |
| --- | --- | --- |
| It has no code that makes own requests, as no build has today | No network connection | No network connection. The run is watched for 70 minutes |
| It makes own requests, and a check is on by default. That is a test build: no release has a check on by default until a qualified lawyer has answered that specification's question 1 in writing (changed after the legal review of #176's questions: this cell used to read "It makes own requests, and both switches are on, as they are in a new profile") | No network connection, and so no lookup of the host's name, which is made only before a connection ([its section 3.6](own-requests.md#36-requests-the-system-makes-for-the-browser)). Opening the window and the welcome page sends nothing ([principle 4 of the UX direction](ux-direction.md#51-principles)), and no check is made at the moment the screen is finished | One check. Its request for the index is made no later than 70 minutes after the screen was finished; if the index names a newer lists file or a newer version, a request for each follows straight after. The run is watched until that check has ended, and in all that time nothing else is connected to. Two things that come with the check are expected and are not faults: the lookup of the host's name, and, on Windows and macOS, a question that the system may put to the issuer of the host's certificate (its section 3.6 and its fact N14) |
| It makes own requests, and both checks are off by default, as in every release until then (changed after the legal review of #176's questions: a new row) | No network connection. The welcome page shows the switch of each check, off (FH7); a copy that someone else updates has only the one for the lists | No network connection, for as long as the script turns no switch on. The run is watched for 70 minutes |

The 10 and the 70 minutes are [rule UW3 of that specification](own-requests.md#71-the-rules), and what its rule UW4 says of the run in which the screen is finished: the first check is made between 10 and 70 minutes after the screen is finished, at a moment drawn at random, and never at that moment itself (row 2 of [its section 7.2](own-requests.md#72-worked-days)). A check that is drawn for the seventieth minute begins then, so the second row is watched until the check has ended, and not for 70 minutes flat. The check does end: the code that makes the requests gives up on an answer after a fixed time ([its rule UC6](own-requests.md#52-the-rules)).

Two things take the check out of those 70 minutes, and the second row keeps both away. If the computer sleeps before the check has been made, the wait is drawn anew when it wakes, and the check comes 10 to 70 minutes after the waking; that is the exception in its rule UW4 for the run in which the screen is finished. If both switches are off, there is no check at all ([its rule UO4](own-requests.md#91-the-rules)). Where they are off by default, that is the third row (changed after the legal review of #176's questions); where the script turned them off, it is a run of its test UT5 and is not repeated here. What the requests hold is not this test's matter either: its tests UT1 and UT2 compare them byte for byte.

No automated test may reach the makers' host ([rule UR5 of that specification](own-requests.md#4-the-rules-about-the-list)). The second and the third row are therefore run on a test build, whose requests go to a stand-in host on the test machine, and a release build cannot be pointed there ([its test UT9](own-requests.md#129-ut9-release-checks)). They count among the runs of [its test UT5](own-requests.md#125-ut5-off-is-off), those with a new profile in which no setting was touched, begun here at the first-run screen (changed after the legal review of #176's questions: this used to speak of the second row alone). The stand-in host, the watcher and a clock that the test can move, so that 70 minutes need not be waited out, are shared with that specification's tests (its follow-up 10). Until such a build exists, the first row is the whole of this part of the test.

### 13.3 FT3: the keyboard, in the window

In the window's self-check, with real key presses: runs 3, 8, 9 and 10 of section 10.3. After each, the record is read from the profile and compared with the row. Run 8 must leave no record and the message on screen.

### 13.4 FT4: nothing chosen in advance

When step 2 opens, the state of both choices is read and neither is chosen. The two choices are drawn and their sizes compared: the boxes they take differ only by the length of their text. On step 1, the two buttons have the same height and the same colours.

### 13.5 FT5: the words

Of the text module: no string of the screen contains "donat", in any capitals (FX4); none contains the application's name or the project's, and none but the strings that are legal wording contains the company's (FX3; changed after the legal review); the strings of the installer's steps are the same strings (FI1). Of a release build only: no string contains "PLACEHOLDER" (FN9), and neither does the list of versions, `TERMS.txt`, `PRIVACY.txt` or the help of the headless program. While the legal texts are missing, this last check fails, and that is its purpose: the screen cannot be released with a placeholder on it. Also of a release build: `TERMS.txt` and `PRIVACY.txt` hold the same texts as the two views of section 5.3, the first line of each is its identifier, and the two identifiers have the form of FN8 and are the last of the list of versions (FN7, FN13).

### 13.6 FT6: what the modes do

For each mode, after the screen is finished with it, the four settings have the values of section 7.1. Then, with two test servers on `127.0.0.1` and `127.0.0.2`, which are two sites ([rule SW1 of the site button](ux/site-button.md#71-the-rules)):

| Do | User-friendly | Privacy first |
| --- | --- | --- |
| A page of the first server embeds a page of the second, which sets a cookie and reads it back; then a page of the second server itself reads its cookies | The embedded page reads its cookie back; the second server's own page does not see it | The embedded page gets no cookie |
| Sign in at the first server; close the browser; start it; load the page | Still signed in | Signed out |
| The same, with the first server on the list of sites to keep | | Still signed in |
| The same, but the program is killed and not closed | Still signed in | Signed out, and the server receives no cookie on the first request after the start (FC9) |
| Follow a link to an `http:` address of a test server that does not answer with encryption | The page loads, marked "Not secure" | The page of #77 asks first; the test server has received nothing without encryption |

A sentence of section 6.3 is shipped only in a build in which its row passes (FP4).

### 13.7 FT7: switching

In the window, the rows of section 8.3: after each switch, the four settings, whether a question was shown, and that the cookie of a signed-in test page is still there until the browser is closed.

### 13.8 FT8: the hand-over

Rows 2, 4 to 7 and 21 of section 3.3, with a hand-over written by the test in the place the installer will use. Row 2 must open the browser's window without showing the screen, and the hand-over must be gone afterwards (FI2).

### 13.9 FT9: sizes

Both steps, a full text and the comparison, at 100%, 150% and 200% scaling, with text at 200%, in the smallest window the system allows, in the light, dark and high-contrast palettes: every control can be reached and is whole, the buttons stay in view (FL2), and no text is cut.

### 13.10 FT10: names and types

Once the window builds the tree of [the route for screen readers](accessibility-route.md): a test that reads the tree and compares it with the table of section 11.

### 13.11 FT11: step 1 shown again

(Changed after the legal review: a new test.) Rows 13 to 20 of section 3.3 as tests of the function that decides what a start shows, each with a record and a list of versions that the test supplies. Then, in the window, runs 15 to 18 of section 10.3. After run 15 the record has one entry more and is otherwise the same. After runs 16 and 18 it is the same, byte for byte. After run 17 the new entry names a notice and no terms. In every run no browser window was opened, and nothing was sent, before the step was finished (FR11).

## 14. What this needs from the browser's engine and the window

The code was read on `dev` at commit `bb29cb4217`, on 10 December 2026. It was read, not run, and only the files named were looked at, so "not found" means not found there.

| Needed for | What was found | What is missing |
| --- | --- | --- |
| FR2, FR5: nothing written and nothing sent before the end; one profile folder | The screen needs no engine: it is drawn by the interface. The window as it is today starts the engine with its default settings and "sets no configuration or storage directory" ([docs/shell.md](../shell.md#what-is-there-and-what-is-not)); the comment on `Opts::storage_directory` in `components/config/opts.rs` says a temporary directory is used when none is given. | A profile folder that the window chooses, makes only at the end, and gives to the engine; the engine started only after that. Whether the engine writes or connects when it starts, before a page is asked for, is not established; FT2 would show it. |
| `cookies.third_party` | `ServoCookie::appropriate_for_url` in `components/net/cookie.rs`, which decides whether a cookie goes with a request, ends with two notes: "TODO: Apply same site checks" and "TOOD: Apply Partitioning checks". There is one jar for ordinary windows and one for private ones (`create_public_http_state` and `create_private_http_state` in `components/net/resource_thread.rs`). | Both values. For "partitioned": jars, and the other kinds of storage, keyed by the site in the address field as well. For "blocked": no cookie and no storage for a site shown inside another. |
| `site_data.clear_on_close`, FC8 to FC10 | `SiteDataManager` in `components/servo/site_data_manager.rs` lists the sites that have data (`site_data`), clears by site (`clear_site_data`) and clears all cookies (`clear_cookies`). It knows three kinds of storage and says more "may be added in the future". `NetworkManager::clear_cache` clears the cache whole. When it exits, the network code writes `cookie_jar.json`, `auth_cache.json` and `hsts_list.json` into the storage directory (`resource_thread.rs`). | Clearing every kind of storage the engine has (`components/storage` also holds `indexeddb`, `cache_storage.rs` and `client_storage.rs`). Clearing the remembered sign-ins of `auth_cache.json` by site. An order at exit in which deleting comes before those files are written, and a way to delete at the next start, before any request, after a crash. It clears ordinary and private data together. |
| `connections.https_only` | `components/net/hsts.rs` upgrades requests to hosts that asked for it or are on a list that comes with the engine (`apply_hsts_rules`). `should_upgrade_request_to_potentially_trustworthy` in `components/net/fetch/methods.rs` upgrades when a page asks for its own requests to be upgraded. `WebViewDelegate::request_navigation` lets the window allow or refuse a navigation whose address it is given. | Trying `https:` first for every `http:` navigation, and telling the window when that fails so that it can ask. The window can refuse a navigation but cannot change its address there; whether refusing and loading the `https:` address instead keeps a sent form and the history right was not looked at. |
| `fingerprinting.protection` | A search for "fingerprint" in `components/net`, `components/servo`, `components/config`, `components/shared/embedder` and `components/shared/net` found one thing: `components/shared/net/lib.rs` sends one language in `Accept-Language`, "To reduce fingerprinting". | Everything else. `components/script`, where most of what a page can read about the computer is decided, was not read. |
| FK2 to FK8: focus on buttons, a group of two choices, a heading and a region of text | [The route for screen readers](accessibility-route.md#52-what-iced-does-not-give-us): in the toolkit as published, only the text field and the text editor can hold the keyboard. | Focus kept by the interface, with a visible ring, for every control of this screen. |
| FC9: tabs brought back after a crash | Not looked at. | Whether a restored tab can be held back until the deletion is done. |

## 15. Settings this specification needs

| Setting | Values | Default | Where a person changes it |
| --- | --- | --- | --- |
| `protection.mode` | `user-friendly`, `privacy-first` | none: the person chooses, in the installer or on the screen (FM2) | Settings, Privacy and protection (FC1) |
| `cookies.third_party` | `partitioned`, `blocked` | the mode's value (section 7.1) | Settings, Privacy and protection, under the mode (FC6) |
| `site_data.clear_on_close` | `off`, `on` | the mode's value | The same |
| `connections.https_only` | `off`, `on` | the mode's value | The same |
| `fingerprinting.protection` | `standard`, `strict` | the mode's value; neither does anything yet (FP6) | Not shown until there is a protection |
| `site_data.keep_for_sites` | a list of site names | empty | Settings, Privacy and protection (FC8); the panel of the site button, if follow-up 3 is taken up |
| The record (FR9) | finished or not; the mode; and for each time step 1 was finished: the terms accepted then, if any were, the notice shown, the date, and who asked | none | Nowhere. It is written when the screen is finished, and gains one entry when step 1 shown again is finished (FR11). About shows what it holds (FN13) |

The names are proposals for #79, which owns how settings are named and stored. `protection.mode` is the setting that [section 13 of the site button](ux/site-button.md#13-settings-this-specification-needs) left to this document to name.

There is no setting for showing the screen again, for skipping it, or for hiding the welcome page. A person who wants to see the texts again finds them in Settings, under About (FN7).

## 16. For the owner, and for the lawyer

**No decision is needed to build the screen.** It cannot be released until the legal texts are approved (FN9), and what the two modes say cannot be released before the engine can do it (FP4). Eight things are the owner's to know or to weigh. The orchestrator decided the first seven on 10 December 2026, the owner having asked the team to go by its own recommendations ([the comment on #129](https://github.com/Preckster/project-sisu/issues/129#issuecomment-7597078053)); each decision stands under its note. Note 8 is new.

1. **The words are proposals.** Every sentence of the screen is in section 12. The tone of voice is the owner's; a change of words must not change what a sentence states, and the two descriptions must stay equal in weight (FM3, FM4). **Decided:** the proposed sentences stand.
2. **History is kept in Privacy first.** The issue's working decision names cookies and site data. This document does not add history, on the judgement that the private window is the tool for forgetting where one has been (section 7.4). If Privacy first should also forget history at close, that is one more row in section 7.1 and one more sentence in the description. **Decided:** kept, as written.
3. **Whether changed terms are shown again.** **Decided, and now specified** (changed after the legal review): step 1 is shown again, once, when the terms or the notice change in a way that matters ([FR11](#31-the-rules)). It adds a row to the list of times the browser speaks first ([section 5.12 of the UX direction](ux-direction.md#512-updates-and-attention)); that document is not changed here ([follow-up 14](#17-proposed-follow-ups)).
4. **Whether User-friendly should also ask before a public page without encryption.** Google announced that Chrome would do so by default from October 2026, and reported fewer than one warning a week for the median person in its trial.[17] Whether that default has arrived was not checked in a running Chrome; Chrome's help page still described the setting as one to turn on.[18] This document keeps the issue's working decision: the question is asked in Privacy first only. **Decided:** as written.
5. **The headless program.** It has no window, so it cannot show this screen (FR10). **Decided:** it goes with question 9 below. Since the legal review, the two texts reach the people who run a published build of it by notice: two commands, a line in its help and version output, and the files in every package ([its own page](../headless.md#the-terms-of-use-and-the-privacy-notice); changed after the legal review). Whether notice is enough is one of the two questions below that are left to a qualified lawyer.
6. **The public addresses of the two texts need a website.** The roadmap lists the domain as an open question. Until there is one, the line "This text is also at ..." and its button are left out of the view of section 5.3, and FN7 has three ways, not four. **Decided:** left out until there is a domain.
7. **Cookies of embedded sites in User-friendly need the larger piece of engine work.** Keeping them apart is harder to build than refusing them (section 14). If only refusing is ready for the first release, the two modes would not differ in that setting, and by FP4 its sentence leaves both descriptions. The alternative, refusing them in both modes until partitioning exists, is what WebKit's makers described for Safari in 2020[9] and would be honest too; it breaks more sites in the mode that is named for not doing so. **Decided:** refused in both modes until partitioning exists; the modes differ in this setting once it is built. Sections 6 and 7 describe the screen with partitioning built, and are not changed by the decision: until then FP4 keeps the setting and its two sentences off the screen.
8. **A person who does not accept changed terms cannot use that version.** (Changed after the legal review: a new note.) Step 1 shown again has no way past it but its right-hand button (FR11). Two things follow, and both are for the owner to weigh before the first change that matters is published. First, such a person keeps their profile on the computer but cannot open it with this version, so they cannot reach their bookmarks to take them elsewhere. This document recommends a way to save the bookmarks as a file from that step, without accepting ([follow-up 15](#17-proposed-follow-ups)); it is not specified here. Second, a version that carries changed terms also carries its security fixes, and those reach nobody who declines. So changes that matter should be rare, and where it can be done they should not come in a release that exists to fix a flaw.

**The questions for the lawyer.** The team's legal counsel has been through all nine (#172). Its memo is kept privately; [its comment on #172](https://github.com/Preckster/project-sisu/issues/172#issuecomment-7597923234) gives the state of each question, which the table repeats, with what this document says as a result. "Answered" means that the review gives an answer the screen can be built against. "For a lawyer" means that it gives a provisional answer, which a qualified lawyer has to settle. All nine answers, and both texts, go to a qualified lawyer before any release.

| # | Question | State | In this document |
| --- | --- | --- | --- |
| 1 | Is pressing "Accept and continue" enough to accept the terms, or is a tick box, or reading to the end, needed (FN5)? | Answered | FN5 stands: a button, no tick box, no gate |
| 2 | Does the project need to be able to show that a person accepted? | Answered | The record stays on the person's computer and is sent to nobody. It now says which terms were accepted and which notice was shown, each time (FR9), and every published version of the texts is kept (#178) |
| 3 | Does acceptance in the installer count for the browser, and only for the account that gave it (FI2)? What of an installation made by an administrator for other people (FI3)? | Answered | FI2 to FI4 stand: the hand-over counts for the account that gave it, and every other account is asked at its first start |
| 4 | Is the short notice on step 1 the notice itself or a summary of it, and which holds if they differ? | Answered | The short text and the full text are one text under one identifier, and are changed only together (FN8) |
| 5 | What has to happen when the texts change? | Answered | FR11, FN13 and section 5.5 |
| 6 | Is there an age below which a person cannot accept, and does the screen have to ask? | Answered | The screen asks no age (FN12) |
| 7 | Are English-only texts enough in each place where the browser is offered (decision 7)? | For a lawyer | FX2 stands: English only |
| 8 | Does quitting need to do more than end the program: for instance, must the installer then remove what it installed (FI5)? | Answered | FN10 stands for the browser. In the installer the two steps come first, or cancelling removes everything (FI1, FI5) |
| 9 | Do the terms apply to the headless program, and how are they brought to its users? | For a lawyer | By notice, as [its own page](../headless.md#the-terms-of-use-and-the-privacy-notice) says (FR10) |

## 17. Proposed follow-ups

When this document was merged none had been filed. Since the legal review the orchestrator has filed four issues: #176 (update checks and the blocker's lists), #178 (the archive of the legal texts) and #179 (licences and notices), which items below point to, and #177 (crash reports), which section 5.4 points to. Items 14 to 19 were added after the legal review and had not been filed then; item 17 has since been taken up in #218.

1. **For #79, settings:** the control that switches the mode, with the words of the screen (FC1, FM11); the question before a switch (FC4, FC6); the four settings under it, with "Changed by you" and "Put back" (FC6); the list of sites to keep (FC8); the line about open pages, and whether to offer a button that reloads them (FC5); `about:terms` and `about:privacy` under About (FN7); the names of the settings of section 15. Since the legal review: the list of versions of the two texts, with what the person accepted and was shown (FN13), and whether earlier versions can be read in full there; and the page of licences and notices (FN7, #179).
2. **For #78, the welcome page:** FH1 to FH7 (changed after the legal review of #176's questions: FH7 is new, and FH6 says more of the sentence about the makers). In particular whether the page names the mode that is on, which tab is in front when the browser was started with an address (FH3), and what the page says to a person whose installer asked the questions.
3. **For #75, the site button:** in Privacy first, the sentence "What sites store is deleted when you close the browser." in the panel's section about the site's data, which that specification already worded; a switch there to keep this one site (FC8); the words ", with your changes" on the line that names the mode (FC7); and what the panel shows for a site that was opened without encryption after the person agreed.
4. **For #77, the broken-site flow:** the page that asks before a page is opened without encryption in Privacy first; how long an answer holds; which addresses are never asked about, the computer's own at least; and that it is the same page as the one shown when `https:` does not answer.
5. **For #76, permission prompts:** whether an embedded site may ask the person for its own cookies, as the Storage Access API allows in Safari "with mandatory user control",[9] in which mode, and with what words.
6. **The engine:** the gaps of section 14, each as its own piece of work: cookies and storage keyed by the site in the address field; refusing them to embedded sites; clearing every kind of storage, by site and for all sites but a list, at exit and after a crash; trying `https:` first; a profile folder made only when the screen is finished; and a survey of what a page can read about the computer, before any fingerprinting protection is promised.
7. **The installer,** when it is designed: its two steps from the same strings (FI1); where the hand-over is kept so that only the same account reads it (FI2); that the two steps come before anything is installed, or that cancelling removes everything (FI1, FI5; changed after the legal review); silent installs (FI3); whether an installer that updates may ask step 1 again (FR11).
8. **The legal texts:** drafted in the legal review (#172) and not approved. Still owed: their approval by a lawyer and the owner, with the company's details (FX3); their identifiers (FN8) and the archive of every version (#178); their public addresses (note 6 of section 16); the check on release builds (FT5). The two questions of section 16 that are left to a lawyer go with them, and so do the six strings of step 1 shown again, for a reading (section 5.5).
9. **Tests and the self-check:** how a test supplies the record for its throwaway profile, so that no person can use the same way to skip the screen (FR10); FT2 on Windows, which has the same open point as [follow-up 3 of the address field](ux/address-field.md#12-proposed-follow-ups).
10. **For #81, the usability test:** whether people can say, after reading step 2, what will be different tomorrow in each mode; whether the mode that stands first is chosen more often for that reason (FM3); whether "a site shown inside another site" is understood; whether people believe the sentence about quitting; whether they find the mode again in Settings.
11. **Fingerprinting:** when the browser gains its first protection, the sentence, the row and the test that FP6 asks for.
12. **Delete the model** in `docs/design/first-run/model/` when the unit tests of section 13.1 exist.
13. **The mode can be seen from outside.** Decide whether anything should be done about a site being able to tell which mode is on (FP3), or whether saying so is enough.
14. **For the UX direction:** one more row in its list of the times the browser speaks first (its section 5.12): step 1 shown again after a change that matters (FR11).
15. **A way out for a person who does not accept changed terms** (note 8 of section 16): saving the bookmarks as a file from step 1 shown again, without accepting. #83 is the issue for bookmarks as a file.
16. **The headless program:** the two commands, the line in the help and version output, `--version` itself, and the files in every package ([its own page](../headless.md#the-terms-of-use-and-the-privacy-notice)).
17. **Update checks and the blocker's lists** (#176): specified since 11 December 2026, in [the specification of own requests](own-requests.md). (Changed after the specification of own requests: this item used to ask, for the time when they would be specified, for the comparison that FX5 asks for and for the row of section 5.4.) Taken up in #218: the row of section 5.4, the paragraph under the table of section 7.2, the row of FX5, the last row of the comparison and test FT2 now agree with it. Still owed, and none of it can be done in this document: the comparison of the privacy notice with its facts, in the way [its section 11.4](own-requests.md#114-how-the-comparison-is-made) sets out, and of the sentence of FX5 with the table of its section 11.3, both of which the owner and the lawyer make before a release; its tests UT1 to UT5, which need code that does not exist; the test build, the stand-in host and the clock that the second and the third row of FT2 need (its follow-up 10); and a line in its rule UR5 and in its test UT5 that names those rows of FT2 among the runs that may reach the stand-in host. (Changed after the legal review of #176's questions: the answer to its question 3, on whether the sentence and the row may stand beside a daily request, stood in this list. The question has been through the review, and its rules UN4 and UN5 are what follows. The list also spoke of the second row of FT2 alone.)
18. **The list of versions as a file** that the build, the browser, the headless program and the archive of #178 all read, and who sets the mark "a change that matters" in it (FR11, FN13).
19. **The Windows test build** that the checks keep for download since #122 ([docs/shell.md](../shell.md#download-a-windows-build)): whether a build for testers needs the two texts, the two files or a notice of its own. It is a question for the team's legal counsel, and it is not weighed here ([section 18](#18-assumptions-and-limits)).

## 18. Assumptions and limits

- **Nothing here has been built, and nobody has used it.** The tables of sections 3.3, 6.3, 6.4, 7.1, 7.2, 8.3, 8.4, 10.2, 10.3 and 12 and the four drawings of the screen come from a model in another language than the browser's. Section 13.1 exists to catch the differences.
- **This document is not legal advice and contains no legal text.** The questions of section 16 are the author's guesses at what a lawyer will want to settle. There may be others. The legal review (#172) was made by the team's legal counsel and not by a qualified lawyer; #172 records that both texts and all nine answers go to one before any release. What changed here after that review is a set of rules about the screen. None of it is legal wording, and the reasons of law behind it are not in this document.
- **Judgements, not findings:** the order of the two steps beyond what the UX direction says (FR3); that nothing is recorded until the end (FR5); 640 pixels (FL2); "Quit" at the left and no default button (FN3); the word "Quit", and that Escape does not quit (section 10.1); User-friendly first (FM3); three sentences and 25 words (FM4); "a site shown inside another site" for "third party" (section 2); the same blocking in both modes, and history kept in both (section 7.4); that nothing is deleted at a switch, and that no page is reloaded (FC3, FC5); that a switch puts back what was changed by hand (FC6); that the list of sites to keep does not cover embedded sites (FC8); the address in a second tab, in front (FH3). Since the legal review: that step 1 shown again cannot be passed without an answer, that its right-hand button reads "Continue" when only the notice changed, that an identifier the browser does not know brings the step back, the order of the lines under "What has changed", and that a deletion owed after a crash waits for the step (FR11, FC9); that the sentence about accepting is counted with the terms (FX6); the words of the six strings for that step (section 5.5); the names `TERMS.txt` and `PRIVACY.txt` (FN7).
- **A site can tell which mode is on** by what happens to its cookies (FP3). The mode is one more thing that sets one browser apart from another. Nothing in this document hides it.
- **"A build that is published" means a release.** Since #122 the checks keep a Windows test build of the window for download (for 7 days since #592): a debug build for testers, with no first-run screen and none of the texts. The rules here about files beside the program (FN7) and about placeholders (FN9) were written for releases. Whether a test build owes anything of the kind was not looked at ([follow-up 19](#17-proposed-follow-ups)).
- **Nothing about step 1 shown again has been tried,** and no other browser was looked at for it. Section 7.5 says how Firefox asks for its terms at first run, and nothing about what any browser does when its terms change.
- **The engine's code was read, not run** (section 14), and only the files named.
- **Since the specification of own requests** (#218): nothing about the three requests has been built, there is no host for them, and no build makes them. The 10 and the 70 minutes of test FT2 are that specification's numbers, and judgements there ([its section 17](own-requests.md#17-assumptions-and-limits)); if they change there, FT2 changes with them. That the second and the third row of FT2 count as runs of its test UT5 is this document's reading (changed after the legal review of #176's questions: this used to speak of the second row alone). Its rule UR5 and the last row of its test UT5 let only that specification's own tests reach the stand-in host, while its follow-up 10 names FT2 among the tests that share that host; follow-up 17 here asks for a line there that settles it. The words of the comparison's last row were decided by the orchestrator, and whether the row and the sentence may stand beside a daily request was with the lawyer when this item was written (its question 3; changed after the legal review of #176's questions: see the next item).
- **Not built, and not tried** (changed after the legal review of #176's questions: a new item, for #233): the question on the welcome page (FH7) is not built. The welcome page that is built today shows the sentence about the makers without it, in a build that makes no own request, where that specification's rule UN2 allows it. About nine lines for the short notice is the room that the issue asks for. No text of that length has been set in the window, and whether step 1 then fits without scrolling is as open as it was (FN1). That specification's question 3 has been through the review; its question 1, on whether a check may be on before the person has been asked, is with a qualified lawyer.
- **The installer does not exist,** and nothing is known about the toolkit it will use. FI1 may turn out to be more than it can do; the rule says what happens then.
- **What other browsers do** is taken from their makers' pages, read on 10 December 2026, and from the record of what was seen that day ([ux/observations.md](ux/observations.md)). No installer of another browser was run, so nothing here says what their installers ask. A statement about another browser is a statement about that day. Four of the sources are makers' statements from earlier years (March 2020, February 2025, April 2025 and October 2025 are the dates of [9], [22], [12] and [17]) and say what was announced or decided then.
- **Google's figure of fewer than one warning a week** is from its own trial, in Chrome 141, of its own design, which does not warn again and again about a site that a person visits regularly.[17] It is not a forecast for this browser.
- **No user of a keyboard alone, of a screen reader, of a high-contrast theme or of large text has been asked.** The sentences in quotation marks in section 11 are what a screen reader is expected to be given. None was heard.
- **The made-up values** are the identifiers `terms-0001`, `terms-0002`, `terms-0003`, `privacy-0001` and `privacy-0002` (only their form is fixed, by FN8; no text has been published), the address `https://example.org/terms/terms-0001`, the dates in section 10.3, the two people of section 3.3 and the three sites of section 8.4.

## Sources

Each page was fetched on 10 December 2026. Under each is the wording this document relies on, copied from the page and compared with the page's text by a program before it was accepted. That check shows the words were on the page; whether they support what is said here is the author's reading. Source [24] is a list of names, and the lines under it are entries of that list.

<!-- sources: generated from the ledger -->

- [1] https://www.w3.org/TR/WCAG22 — W3C: Web Content Accessibility Guidelines (WCAG) 2.2
  - "All functionality of the content is operable through a keyboard interface without requiring specific timings for individual keystrokes"
  - "then focus can be moved away from that component using only a keyboard interface"
  - "focusable components receive focus in an order that preserves meaning and operability"
  - "Any keyboard operable user interface has a mode of operation where the keyboard focus indicator is visible."
  - "The size of the target for pointer inputs is at least 24 by 24 CSS pixels"
  - "The visual presentation of text and images of text has a contrast ratio of at least 4.5:1"
  - "Color is not used as the only visual means of conveying information"
  - "If an input error is automatically detected, the item that is in error is identified and the error is described to the user in text."
  - "For web pages that cause legal commitments or financial transactions for the user to occur"
  - "that modify or delete user-controllable data in data storage systems"
  - "Submissions are reversible."
  - "A mechanism is available for reviewing, confirming, and correcting information before finalizing the submission."
  - "Components that have the same functionality within a set of web pages are identified consistently."
  - "text can be resized without assistive technology up to 200 percent without loss of content or functionality"
  - "status messages can be programmatically determined through role or properties such that they can be presented to the user by assistive technologies without receiving focus."
  - "Changing the setting of any user interface component does not automatically cause a change of context unless the user has been advised of the behavior before using the component."
  - "the name contains the text that is presented visually"
- [2] https://www.w3.org/WAI/ARIA/apg/patterns/radio — W3C WAI-ARIA Authoring Practices Guide: Radio Group Pattern
  - "Some implementations may initialize the set with all buttons in the unchecked state in order to force the user to check one of the buttons before moving past a certain point in the workflow."
  - "If a radio button is checked, focus is set on the checked button."
  - "If none of the radio buttons are checked, focus is set on the first radio button in the group."
  - "Space: checks the focused radio button if it is not already checked."
  - "move focus to the next radio button in the group, uncheck the previously focused button, and check the newly focused button."
- [3] https://www.w3.org/WAI/ARIA/apg/patterns/dialog-modal — W3C WAI-ARIA Authoring Practices Guide: Dialog (Modal) Pattern
  - "to a static element at the start of the content and initially focus that element"
  - "it may be advisable to set focus on the least destructive action"
  - "When a dialog closes, focus returns to the element that invoked the dialog unless either:"
- [4] https://www.deceptive.design/types/preselection — Deceptive Patterns: Preselection
  - "The user is presented with a default option that has already been selected for them, in order to influence their decision-making."
  - "people tend to go with the option that is already chosen for them"
- [5] https://www.nngroup.com/articles/ten-usability-heuristics — Nielsen Norman Group: 10 Usability Heuristics for User Interface Design
  - "They need a clearly marked "emergency exit" to leave the unwanted action without having to go through an extended process."
  - "Either eliminate error-prone conditions, or check for them and present users with a confirmation option before they commit to the action."
- [6] https://support.mozilla.org/en-US/kb/enhanced-tracking-protection-firefox-desktop — Mozilla Support: Enhanced Tracking Protection in Firefox for desktop
  - "When you download Firefox, all protections included in Standard Enhanced Tracking Protection are already enabled."
  - "Cross-site tracking cookies (other third-party cookies are isolated)"
  - "All cross-site cookies"
  - "You may encounter breakage on some sites when you’re in Strict Enhanced Tracking Protection."
  - "button to apply your new privacy settings."
  - "reload all tabs retina"
- [7] https://support.mozilla.org/en-US/kb/introducing-total-cookie-protection-standard-mode — Mozilla Support: Introducing Total Cookie Protection in Standard Mode
  - "works by maintaining a separate cookie jar for each website you visit"
  - "There should be no noticeable effect on your browsing and sites should continue to work as before."
- [8] https://developer.mozilla.org/en-US/docs/Web/Privacy/Guides/State_Partitioning — MDN: State Partitioning
  - "Rather than block access to certain stateful APIs in a third-party context, Firefox provides embedded resources with a separate storage bucket for every top-level website."
- [9] https://webkit.org/blog/10218/full-third-party-cookie-blocking-and-more — WebKit blog: Full Third-Party Cookie Blocking and More (24 March 2020)
  - "this time as the first mainstream browser to fully block third-party cookies by default"
  - "we shipped the Storage Access API two years ago to provide the means for authenticated embeds to get cookie access with mandatory user control"
- [10] https://brave.com/shields — Brave: Brave Shields
  - "Brave blocks both third-party cookies and third-party storage (e.g. storage in iframes) by default"
  - "By default, Brave protects you from tracking based on your browser fingerprint, by randomizing that fingerprint."
- [11] https://support.google.com/chrome/answer/95647?hl=en — Google Chrome Help: Delete, allow and manage cookies in Chrome
  - "You can allow or block third-party cookies by default."
  - "If third-party cookies are blocked, some sites that rely on them may not work as expected."
  - "If you delete cookies, you may get signed out of sites that remember you."
- [12] https://privacysandbox.com/news/privacy-sandbox-next-steps — Google, Privacy Sandbox: Next steps for Privacy Sandbox and tracking protections in Chrome (22 April 2025)
  - "we've made the decision to maintain our current approach to offering users third-party cookie choice in Chrome"
- [13] https://mullvad.net/en/browser/hard-facts — Mullvad: The Mullvad Browser hard facts
  - "Private browsing does not save your browsing information, such as history and cookies, and leaves no trace after you end the session."
  - "This means that when you close the Mullvad Browser, you don't have to worry about cookies and cache making you traceable."
  - "HTTPS-Only Mode enabled in all windows"
  - "To mitigate browser fingerprinting, privacy.resistFingerprinting is enabled."
- [14] https://librewolf.net/docs/features — LibreWolf: Features
  - "Delete cookies and website data on close."
  - "Enable HTTPS-only mode."
- [15] https://librewolf.net/docs/faq — LibreWolf: Frequently asked questions
  - "How do I stay logged into specific websites?"
  - "To add the current site, press the shield icon in the address bar and toggle on "Always store cookies/data for this site"."
  - "HTTP can still be allowed for certain sites."
- [16] https://support.mozilla.org/en-US/kb/https-only-prefs — Mozilla Support: HTTPS-Only Mode in Firefox
  - "If HTTPS-Only Mode is enabled and an HTTPS version of a site is not available, you will see a Secure Site Not Available page."
  - "Exceptions can be applied temporarily for a single browsing session, or permanently."
- [17] https://security.googleblog.com/2025/10/https-by-default.html — Google Security Blog: HTTPS by default (28 October 2025)
  - "One year from now, with the release of Chrome 154 in October 2026, we will change the default settings of Chrome to enable “Always Use Secure Connections”."
  - "This means Chrome will ask for the user's permission before the first access to any public site without HTTPS."
  - "In Chrome 141, we experimented with enabling “Always Use Secure Connections” for public sites by default for a small percentage of users."
  - "the median user sees fewer than one warning per week"
  - "Chrome will not warn the user about that site repeatedly"
  - "acquiring an HTTPS certificate for a private site unfortunately remains complicated"
- [18] https://support.google.com/chrome/answer/10468685?hl=en — Google Chrome Help: Manage Chrome safety and security
  - "When you turn on Always use secure connections, Chrome upgrades URLs to use HTTPS and displays a warning before you visit a site that doesn’t support it."
- [19] https://support.mozilla.org/en-US/kb/firefox-protection-against-fingerprinting — Mozilla Support: Firefox's protection against fingerprinting
  - "Both Known Fingerprinters Protection and Suspected Fingerprinters Protection are enabled in Private Browsing and when Enhanced Tracking Protection is set to strict."
  - "On rare occasions, these fingerprinting protections can completely break a site in an unexpected way"
  - "it will not be used when this protection is active"
  - "it will have subtle noise that may affect how the image is displayed"
- [20] https://support.microsoft.com/en-us/edge/learn-about-tracking-prevention-in-microsoft-edge — Microsoft Support: Learn about tracking prevention in Microsoft Edge
  - "Basic: Blocks potentially harmful trackers but allows most other trackers and those that personalize content and ads."
  - "Balanced (Recommended): Blocks potentially harmful trackers and trackers from sites you haven’t visited."
  - "This option blocks the most trackers but could cause some websites to not behave as expected. For example, a video might not play, or you might not be able to sign in."
- [21] https://tb-manual.torproject.org/security-settings — Tor Project: Tor Browser user manual, Security levels
  - "This in turn might stop some web pages from functioning properly, so you should weigh your security needs against the degree of usability you require."
  - "Tor Browser, by default, is set to the "Standard" Security Level."
- [22] https://blog.mozilla.org/en/products/firefox/firefox-news/firefox-terms-of-use — Mozilla blog: Introducing a terms of use and updated privacy notice for Firefox (26 February 2025)
  - "We’re introducing a Terms of Use for Firefox for the first time, along with an updated Privacy Notice."
  - "And actually asking you to acknowledge it is an important step, so we’re making it a part of the standard product experience starting in early March for new users and later this year for existing ones."
- [23] https://learn.microsoft.com/en-us/windows/package-manager/winget/install — Microsoft Learn: install command (winget)
  - "Runs the installer in silent mode. This suppresses all UI."
- [24] https://docs.rs/accesskit/latest/accesskit/enum.Role.html — docs.rs: accesskit 0.25.2, enum Role
  - "RadioButton = 16,"
  - "RadioGroup = 102,"
  - "Button = 18,"
  - "Heading = 80,"
  - "Alert = 44,"
  - "Status = 116,"
  - "Window = 133,"
- [25] https://www.rfc-editor.org/rfc/rfc6761.txt — RFC 6761: Special-Use Domain Names
  - "Domain Name Reservation Considerations for Example Domains"

<!-- sources: end -->
