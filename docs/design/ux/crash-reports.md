<!-- Copyright (c) Preck.Dev

     This Source Code Form is subject to the terms of the Mozilla Public
     License, v. 2.0. If a copy of the MPL was not distributed with this
     file, You can obtain one at https://mozilla.org/MPL/2.0/. -->

# Specification: crash reports, with their own consent

- **Status:** a proposal, until the pull request that adds it is merged
- **Date:** 12 December 2026; changed in review, and brought along with `dev`, on 16 December 2026
- **Issue:** [#177](https://github.com/Preckster/project-sisu/issues/177)
- **Builds on:** [the UX direction](../ux-direction.md), principles 3, 4 and 7 and sections 5.8 and 5.12; [the specification of the first-run screen](../first-run.md), sections 5.4 and 7.2 and rules FR1, FR2, FR5, FR10, FR11 and FN10; [the specification of own requests](../own-requests.md), section 3.3, rules UR2, UR4, UC4, UC7, UL1, UL4 and UW7, and its follow-up 11; [the broken-site flow](broken-site.md), sections 4, 9 and 10, rules NM3 to NM5, NR7, NR12, NW2 to NW4, NW8 and NV3, and its follow-up 13; [the specification of settings](settings.md), sections 5.8, 6.5 and 8 and rule EG2; [the specification of tabs](tabs.md), rules TB8, TB9 and TB11, which was merged while this document was in review; [the study of the process split](../process-split.md), section 3.1; and [the roadmap's privacy commitments](../../../ROADMAP.md#privacy-commitments)
- **Touches:** #77 (the broken-site flow), #79 (settings), #81 (the usability test), #88 (a dead content process is reported), #129 (the first-run screen), #172 (the privacy notice and the terms), #176 (own requests), and three things that have no issue yet: the public and the private form, the makers' receiver for crash reports, and a hook in the browser's first process

A browser this young will stop when it should not, often. The roadmap promises that a crash report is sent only if the person opts in, and the UX direction places the question at the time of a crash. This document settles what that means: what the browser keeps of a crash, what a crash report holds and what it never holds, when and how the person is asked, the page on which they see the report, where a report goes while the makers have no computer to receive one, and what has to be true before a button that sends is ever built. Each rule has a short name (CR3, CQ4, CH6 and so on) so that code, tests and review comments can point at it. The names begin with C so that they cannot be confused with the rules of the other specifications.

**Nothing in it sends anything by itself, and nothing in it sends a crash report at all.** A crash report is a text that the person sees in full on a page of the browser, may copy, and may post themselves in a public form. The browser sends no crash report and keeps no copy ([section 8](#8-where-a-report-goes-today)). A button that sends one to the makers is not specified here. [Section 9](#9-a-button-that-sends) has the rules that such a button would have to keep, and says that it is a change to this document first.

It is a specification for a browser that has no crash line, no crash report page, no public form and no receiver yet. Nothing in it has been built, and nobody has used it. It contains no legal text and no reasons of law; what is for the legal counsel is put as questions in [section 16](#16-for-the-owner-and-for-the-legal-counsel). Where a number, a choice or a wording is a judgement and not a finding, the text says so, and [section 18](#18-assumptions-and-limits) collects those places.

## In brief

| Question | Answer |
| --- | --- |
| What does the browser keep of a crash? | A crash record: which part stopped, how, the kind of thread, the place in the program's source and the functions that were at work. It is made from the trace alone. For a part that shows a page it is held in memory with the tab. For the browser itself it is one file in the profile, until the start that asks about it ([section 4](#4-the-crash-record)). |
| What does a report hold? | Four lines always: that it is a crash, which part stopped, how, and the browser's version and kind of computer. For a fault that the program found itself, three more parts: the kind of thread, the place, and up to sixty lines of steps. A description only if the person writes one. Nothing is ticked, because there is nothing to tick ([section 5](#5-what-a-report-holds)). |
| What is never in it? | The engine's own words about the fault, any address, anything of a page, anything typed, any image of memory, the name of a thread, a folder of the computer, another program's name, an identifier, a time, and anything from a private window ([section 5.3](#53-never-in-a-report)). The model built 1,620 reports from a crash with a planted word in each of these, and none came through. |
| What about a private window? | A part that was showing a page of a private window, in any of its tabs, leaves no crash record, and the person is asked nothing ([CR8](#41-the-rules)). |
| When is the person asked? | At the time of the crash, in one line under the toolbar of the tab whose page stopped; for a crash of the browser itself, at the next start that is use by a person. Never in advance: there is no setting, no step of the first-run screen and no tick anywhere ([section 6](#6-the-question)). Some crashes leave no crash record, and then nothing is asked ([section 4.4](#44-crashes-worked)). |
| Is the report shown before anything is done with it? | Always. The line has two buttons, "See the report" and "No". The report is on a page of the browser, in full, and what is copied is the text on that page and nothing else ([section 7](#7-the-crash-report-page)). |
| Where does it go? | Nowhere by itself. The person may copy it and post it in the public form of the broken-site flow, which needs an account and is readable by everyone; the page says both first ([section 8](#8-where-a-report-goes-today)). |
| How long is it kept, and how is it deleted? | The browser keeps a crash record until the question is answered or its tab is closed, the file of a crash of the browser itself until the start that asks about it, and no copy of a report. A post in the public form stays until the makers delete it, which they do when its writer asks ([CW5](#81-the-rules)). For a receiver of the makers, which does not exist, the rules are: 90 days, and sooner at the press of one button ([CH6, CH7](#91-the-rules)). |
| Is anything sent without a click? | No. Of the acts of the crash line and the page, two cause a request: the buttons that open the public form and the private form, each for a fixed address that holds nothing of the report ([section 8.2](#82-what-each-act-sends)). A crash changes no byte of the browser's own requests and sets off none ([CW4](#81-the-rules)). |
| Is there a button that sends a report to the makers? | No, and no build may have one until this document is changed ([CH1](#91-the-rules)). |
| What does the engine do today? | Set as its tests set it, it tells the window that a part stopped, with its own words and a trace, and lets the tab be loaded again (#88). The window of this browser does not set it so: it builds the engine with its defaults and has no hook that logs a fault, and what it then does at a fault of a page was not established by reading. For a crash of the browser itself nothing is kept ([section 3](#3-a-crash-today-and-what-a-crash-report-adds)). |
| What is for the owner? | Six notes in [section 16](#16-for-the-owner-and-for-the-legal-counsel). No decision is needed to merge this document. The largest note: until there is a public form, a report has nowhere to go, and then the browser keeps nothing of a crash and asks nothing ([CV2](#13-every-word)). |

## 1. What issue #177 asks for, and where it is

| Issue #177 and its ticket ask for | Where |
| --- | --- |
| What a report contains, shown to the person before it is sent | [Section 5](#5-what-a-report-holds): the parts ([5.1](#51-the-parts-of-a-report)), three reports worked ([5.2](#52-reports-worked)). That it is shown first: [CQ3](#61-the-rules), [CP2](#71-the-rules), and for the day there is a button that sends, [CH2 and CH3](#91-the-rules) |
| Off by default; asked at the time of a crash, never in advance | [CQ1, CQ2 and CQ5](#61-the-rules); the worked lines of [section 6.3](#63-crash-lines-worked) |
| Where it goes | [Section 8](#8-where-a-report-goes-today); for a receiver, [CH3 and CH4](#91-the-rules) |
| How long it is kept | [CR9](#41-the-rules) for the crash record on the computer; [CW5](#81-the-rules) for a post in the public form; [CH6](#91-the-rules) for a receiver |
| How a person asks for it to be deleted | [CW5](#81-the-rules) for a post; [CH7](#91-the-rules) for a receiver |
| Its own consent and its own text, apart from the terms | [CQ2](#61-the-rules); the text that stands with a button that sends is for the people who write the legal texts ([CH1, CH2](#91-the-rules)) |
| What a crash report would add to what the engine does since #88, and from which process | [Section 3](#3-a-crash-today-and-what-a-crash-report-adds) |
| What must never be in it: page contents, addresses typed, form data, anything from a private tab | [CR3 to CR8](#41-the-rules) and [section 5.3](#53-never-in-a-report) |
| While there is no host: the person sees the report and may copy it or open a public form; nothing leaves the browser by itself | [Sections 7](#7-the-crash-report-page) and [8](#8-where-a-report-goes-today); test [CT4](#14-tests) |
| The two flows, a report of a site and a crash report, apart but alike | [CP7](#71-the-rules) and [CQ9](#61-the-rules) keep them apart; [section 13.2](#132-words-taken-from-the-broken-site-flow) lists the words they share |
| No legal analysis in the repository | [Section 16](#16-for-the-owner-and-for-the-legal-counsel) holds questions only; [section 10](#10-the-facts-for-the-privacy-notice) holds facts |
| Plain British English; no product name | Checked by the model for every string ([section 13](#13-every-word)) |

Other documents handed something to this one. Each is answered here.

| Handed over by | What | Where it is answered |
| --- | --- | --- |
| [Own requests](../own-requests.md#16-proposed-follow-ups), follow-up 11 | "a report is asked for, and is not an own request. It should never ride on a check, and it should not go through the door." | [CW4](#81-the-rules) and [CH4](#91-the-rules) |
| The same, section 3.3 | A crash report goes to "The makers", set off by "A yes to the question after a crash, each time" | To nobody: the browser sends none ([CW1](#81-the-rules)). The row describes a build that this document does not allow yet ([CH1](#91-the-rules)); [follow-up 6](#17-proposed-follow-ups) proposes words for it |
| [The broken-site flow](broken-site.md#19-proposed-follow-ups), follow-up 13, and its rule NR12 | "the question after a crash offers no report of a site, and the engine's page for a crashed tab must not show the trace." | [CP7](#71-the-rules), [CQ9](#61-the-rules) and [CR3](#41-the-rules); the engine's page is in [section 15](#15-what-this-needs-from-the-engine-and-the-window) |
| The same, question 5 of its section 18 | Whether what a "Send" button for a report of a site needs is the same as for crash reports | [Section 9](#9-a-button-that-sends) has the rules for such a button here. They differ from its rule NW8 in one thing, which [CH3](#91-the-rules) names. The questions stay questions ([section 16](#16-for-the-owner-and-for-the-legal-counsel)) |
| [Settings](settings.md#17-proposed-follow-ups), follow-up 14, and its sections 5.8 and 6.5 | Whether this document asks for a switch; and that its sentence "A crash report is sent only if you say yes after a crash, each time; there is no setting for it." stays true only while a report is asked about each time | No switch ([CQ2](#61-the-rules)). No answer is remembered, so each crash that is asked about is asked about anew ([CQ5](#61-the-rules)); not every crash is asked about ([section 4.4](#44-crashes-worked)), and today no report is sent at all. [Follow-up 5](#17-proposed-follow-ups) proposes other words |
| [The first-run screen](../first-run.md#54-facts-the-notice-has-to-agree-with), section 5.4, first row, its section 7.2 and rule FR11 | The fact that a crash report is sent only on a yes to that report; the row "asked about after a crash, each time"; and that whatever is newly sent "is asked about where it happens, as a crash report is" | [Section 10](#10-the-facts-for-the-privacy-notice) has the facts; [CQ2](#61-the-rules). [Follow-up 7](#17-proposed-follow-ups) proposes words for the row, since some crashes are not asked about |

Three follow-ups of [section 14 of the blocker's lists](../blocker-lists.md#14-proposed-follow-ups) were to be brought along with this document if they had not landed: follow-ups 2, 7 and 13. They landed with the pull request of issue #252, where that section says so, and nothing of them is in this pull request.

## 2. Words used here

| Word | Meaning |
| --- | --- |
| A crash | A part of the browser's program stops when it should not: by itself, because it found a fault it could not go on from, or because the system ended it. A page that could not be loaded, a site that does not work and a browser that stops responding are not crashes here; the broken-site flow has them. A part that could not be started is not a crash here either, and no document has it yet. |
| The part that shows a page | One of the processes in which pages are run and laid out. [The study of the process split](../process-split.md#31-the-processes) calls it a content process. When it stops, the tabs it was showing stop and the rest of the browser goes on. |
| The browser itself | The first process: the window, the network, storage and painting. When it stops, everything stops. |
| A fault it found | The program stopped itself at a place in its own code, and left a trace. The engine's code calls this a panic. |
| Lost | The part ended without leaving a trace: the system ended it, it ran out of memory, or it could no longer be reached. |
| The trace | The functions of the program that were at work when it stopped, the newest first. One of them is a step. |
| The engine's words | The sentence that the stopping code puts together about its fault. |
| The crash record | What the browser keeps of one crash ([CR2](#41-the-rules)). It is always called so in full here: "the record" by itself is [the first-run screen's](../first-run.md#2-words-used-here) word for what that screen writes into the profile, and is another thing. |
| The crash line | One line under the toolbar, of as many rows as its sentence needs, that asks about a crash ([section 6](#6-the-question)). It is built like "the line" of [the broken-site flow](broken-site.md#4-the-line-under-the-toolbar), which says what the browser cannot do, and is not one of those lines. |
| The crash report, the report | A text of a few lines made from a crash record. A report of a site is the broken-site flow's, and is always called so. |
| The crash report page | The page of the browser on which a person sees a crash report. Its address is `about:crash`, which is a proposal. |
| The public form, the private form | As in [the broken-site flow](broken-site.md#2-words-used-here): forms on the site that hosts the browser's source. Neither exists yet as that document specifies it. Their addresses here are its made-up ones. |
| The receiver | A computer of the makers that would take crash reports. It does not exist. It is not "the host" of [own requests](../own-requests.md#2-words-used-here), whatever machine it may one day run on ([CH4](#91-the-rules)). |
| Use by a person | A start of the browser that is not the window's self-check, not an automated test and not the headless program, with a profile that owes no step of the first-run screen. A start that shows such a step becomes use by a person at the moment the step is finished, and not before ([CR10](#41-the-rules)). |
| A step that is owed | Whatever of the first-run screen the browser still has to show with a profile before it can be used. With a profile that has no record, that is the screen, or those of its steps that an installer has not asked; where the installer asked both, nothing is owed, and the first start writes the record and is use by a person ([rules FR1 and FR4 of the first-run screen](../first-run.md#31-the-rules), and its rules FI2 and FI4). With a profile that has a record, it is step 1 again, where a later version of a text is marked as a change that matters or the record names a text that the browser does not know (its rule FR11). The profile owes it until it is finished, over as many starts as that takes: a person who quits at the step is shown it again at the next start that shows a window. "Owed" of a step is this document's word. The first-run screen has the rule, and uses the word only of a deletion that waits for the same step (its rules FR11 and FC9). The model has the whole screen and step 1 again, and no installer. |
| The makers | Whoever builds and publishes the browser, as in [the first-run screen](../first-run.md#2-words-used-here). |
| A build | A version of the browser as it is given to people. |

The version, the kind of computer, the paths, the functions and the addresses in the examples are made up. Names that end in `.example` belong to nobody, and `ana` is nobody's name.

## 3. A crash today, and what a crash report adds

The code was read on `dev` at commit `a98ff16975`, on 12 December 2026, and looked at again at `7640fffd0e`, to which the branch was brought before this document was first pushed, and at `441977c763`, which was merged into the branch on 16 December 2026 ([section 15.1](#151-the-engine-and-the-window) says what had changed). It was read, not run. Three programs have to be told apart: the engine as its tests set it, the engine's own window (`ports/servoshell`), and the window of this browser (`preck/shell`). [Section 15](#15-what-this-needs-from-the-engine-and-the-window) names the files.

| What stops | The engine, set as its tests set it | The engine's own window | This browser's window today | What this document adds |
| --- | --- | --- | --- | --- |
| The part that shows a page, at a fault it found | With the option that ends the program at a fault turned off, and with a hook that logs the fault: its logger makes a message of the engine's words and a trace, and the part of the engine that manages tabs tells the window once for each tab: which tab, the words, the trace. The tab is given a page of the engine's own, which can be loaded again | It sets such a hook. The tab shows the engine's page, which prints the words and the trace under "Servo crashed!" | It builds the engine with its default options and sets no hook, so pages run in the window's own process. What happens at a fault of a page was not established. The code that was read shows two ways, and does not rule out a third, in which nothing is told. If any thread of the engine logs an error while it is panicking, a page's or not, the engine ends the program, since the default option for that is on. If none does, the fault shows only when a message can no longer be sent to the page: the window is then told for that tab, with a sentence that carries the text of an error and with no trace, and the tab is given the engine's page. When it is told of a stopped page, the window keeps the words for its self-check and lets the trace go | A crash record made from the trace and from nothing else ([CR2](#41-the-rules)); the question ([section 6](#6-the-question)); the page that shows the report ([section 7](#7-the-crash-report-page)). Nothing of the crash on the tab's own page but the words of the broken-site flow ([CQ9](#61-the-rules)) |
| The part that shows a page, lost | With pages in processes of their own (#88): the same message, with no trace and with a sentence of the engine's: that the process ended, or that it could not be reached. The second carries the text of an error in brackets, so it is not a fixed sentence. The test of #88 ends such a process and sees the window told once, for the one tab | The same; it is started with pages in processes of their own by an option | It has no such processes: the default is one process. The headless program starts the engine's own window with them | A crash record that says the part was lost, and no more. How the process ended is known to the engine at that moment and is not passed on |
| The part that shows a page could not be started | The window is told in the same way, with a sentence that carries the text of an error, and the tab is given no page | The same | The same as above | Nothing: nothing has stopped ([CR1](#41-the-rules)). The window cannot tell this from a part that was lost, but by the engine's words |
| The browser itself, at a fault it found | | Its hook prints the words, the thread and the place to the error output. Started with `--hard-fail` and with pages in its own process, it then ends the process: by a signal on Linux and macOS, by an ordinary exit elsewhere. Without that option it logs the words as an error. Nothing is kept for the next start | No hook of its own was found | A crash record written to the profile at that moment ([CR9](#41-the-rules)), and the question at the next start that is use by a person |
| The browser itself, ended by a signal or by the system | | On Linux and macOS it prints a trace to the error output and lets the signal through again, so that, by its comment, the system can "make a core dump if configured to do so". On Windows it does nothing | Nothing | Nothing: no record and no question ([CR1](#41-the-rules)). The person can say that the browser closed by itself in [a report about the browser](broken-site.md#91-the-rules). What the system does with such a crash is [section 4.5](#45-what-the-system-does-by-itself) |
| A page or the browser stops responding | Not a crash | | | Nothing; the broken-site flow has it |

Five things about today are findings. None of them is a decision, and each is in [follow-up 2](#17-proposed-follow-ups).

| # | Finding | Where | Whom it affects | Severity |
| --- | --- | --- | --- | --- |
| 1 | What this browser's window does at a fault in the code that runs one page was not established. By the engine's default options, which the window leaves as they are, the program is ended as soon as such a fault is logged; the window has no hook that logs one, and without one the fault may show only as a message that cannot be sent | The window's making of the engine; the engine's default options; the two places where the engine learns of a fault ([section 15.1](#151-the-engine-and-the-window)) | Everyone, if the program ends: every tab and window is lost at a fault of one page, and nothing can be asked | not established; major if the program ends |
| 2 | The engine's page for a stopped tab shows the engine's words and the trace | The engine's file for that page; shown by the engine's own window, and by any window that keeps that page | Everyone whose tab stops and is given that page, which may be so in this browser's window today (finding 1). The words can hold what the code was working on ([CR3](#41-the-rules)), and they are put on a page. Whether a site can bring that page up or read it was not established | major in a release that shows that page |
| 3 | The page that takes a stopped page's place is started as not private, whatever the tab was | One line of the engine's handling of a fault | Nobody: corrected in [#604](https://github.com/preck-dev/project-sisu/issues/604) before the window could open a private tab; the new page has the old page's kind | it touched what a private window promises |
| 4 | A crash that the program does not find itself can leave an image of the process's memory with the system, and on Windows the system may offer to send a report of its own. In the engine's own window, started with `--hard-fail` and with pages in its own process, on Linux or macOS, a fault that the program found can do the same: its hook then ends the process by a signal | [Section 4.5](#45-what-the-system-does-by-itself) | Everyone, in an ordinary and in a private window alike. Such an image holds what was on the pages. Not observed | major |
| 5 | Nothing is kept when the browser itself stops | The window | The makers, who cannot learn of the fault, and so in time everyone | minor |

## 4. The crash record

### 4.1 The rules

**CR1. One crash, one crash record, or none.** When a part that shows a page stops, the window makes the crash record from what the engine hands it. When the browser itself stops at a fault it found, the stopping process writes the crash record as its last act, and then ends: it does not go on with a part of itself missing. A browser that is ended from outside, by the system, by a signal or by the power going, writes nothing, because it cannot; so the browser itself leaves a crash record only at a fault it found. A part that could not be started has not stopped, and leaves none; neither does a part that was showing no tab, such as the process of a shared worker, since the engine tells the window of no tab for it. That the browser ends after a fault in its first process is a judgement.

**CR2. A crash record holds what a report shows, and nothing else.** Which part stopped; whether it found a fault or was lost; and, for a fault it found, the kind of thread ([CR4](#41-the-rules)), the place in the program's source where the place can be named ([CR5](#41-the-rules)), and the lines of steps that a report lists, with the number of the rest ([CR6](#41-the-rules)). It is made from the trace alone. It holds no time, no address, no name of a tab or a window, nothing read from the profile and nothing that tells one copy of the browser from another. Whatever is in a crash record is a line of the report that the person will see ([section 5.1](#51-the-parts-of-a-report)); the browser keeps nothing of a crash that it does not show.

**CR3. The engine's words are never kept, shown or sent.** The sentence that comes with a fault is put together by the code at the place of the fault, from fixed words and from whatever that code was working on. The language's own library does this: a failed step "Panics if the value is an Err, with a panic message provided by the Err’s value."[13] Such a value can be part of an address, of a page or of a form. No message that names an address was found in the folders that were read, and nothing stops one; the sentences that the engine makes for a part that was lost carry the text of an error as well ([section 3](#3-a-crash-today-and-what-a-crash-report-adds)). So the window does not keep the words when the engine hands them over, no crash record has a place for them, and the page of a stopped tab does not show them. The place and the trace are names out of the browser's own source, and they are the same for everyone who has the same crash; the words are not. This costs the makers something: [section 18](#18-assumptions-and-limits) says what. Mozilla's documentation for its Android browser describes the other course: "The first line of every stack trace in every crash report contains a reason - why did this crash happen." and "Java, the Android framework, and Mozilla are diligent about making sure that no personally identifiable information is put in any of these messages."[14] This document does not rest on such care, since one message among thousands is enough.

**CR4. A thread is named by its kind, never by its name.** The engine names the thread of a worker after the address of the worker's file. So the name is not used. A crash record says "script", "worker", "network" or another kind of a fixed list of twelve ([section 4.3](#43-threads-by-kind)); a name that is not on the list, or that only begins or ends like one that is, or that is written in other capitals, is "another". One kind is told by how a name begins: a worker's, since the rest of its name is the address that must not be shown.

**CR5. A path is named only where it begins at a place that the build knows, and nothing is cut off the front of any other.** The program holds the paths of its source files as the build wrote them. A crash record names a file in three cases ([section 4.2](#42-paths-cleaned)). A file of the browser's own source, where the path is not absolute and begins with a folder of that source: it is named whole. A file of a package, or of a repository that the build fetched, where the path has the layout in which the build tool keeps them and the package or repository is on the build's own list of what it is made from: it is named from the package or repository, and what stands before is left out. A file of the language's own library, where the path begins with the place that the library's makers give it, under the compiler that this build was made with: it is named from `library`. No other path is named, and that includes a path to the browser's own source that begins with a folder of the computer it was built on. A program cannot tell which part of a strange path is a person's folder: an earlier draft of this rule named such a path from its last folder of the source, and a second reader showed that it then kept a person's folder wherever one stood under a folder with a familiar name. A path that climbs out with `..`, that holds a space, a character that cannot be seen or any character that is not plain ASCII, or that is longer than 200 characters, is not named either. So a build shows places only if it writes the paths of its own source from the source, as the two faults that this repository has on record were written ([section 15.1](#151-the-engine-and-the-window)); a copy that is built otherwise shows steps without places, and gives nothing away.

**CR6. Up to sixty lines of steps, each from a file of the browser's own package.** A step of the trace is one line: the name of the function and, where the program knows them, the file and the line. A step in any file that did not come in the browser's package is not named: it becomes "(outside this browser's own code)", and steps of that kind that follow each other become one line. Mozilla's documentation says of the list of such files in its reports that it helps "because DLLs loaded by antivirus software or malware often cause Firefox to crash"[3]; that list also says which other programs a person has, and [the broken-site flow](broken-site.md#96-beside-the-other-browsers) already keeps other programs out of a report. Where a build holds no names, a step is the file of the program and a number that says where in that file, which is the same for every copy of that build; where neither is known, the line says so. A name that is not one line of visible characters of plain ASCII, or that is longer than 300 characters, is not used. Nor is a name that holds a slash of either kind, as a path does, or that could pass for one of the fixed lines of a report: one that begins with a bracket, or one that reads like the line for the steps that are not listed. A number that a report shows, of a line or of a place in a file, is a whole number from nought up that the program can hold exactly. A report lists sixty lines and then says how many more there were; a crash record keeps those sixty lines and, of the rest, only their number. Sixty and 300 are judgements.

**CR7. No memory.** A crash record is not an image of memory and holds none: not what the processor held, not a piece of the stack, not a piece of a page. Mozilla's reporter collects such things, and Chrome's help lists memory among what a report may hold ([section 5.4](#54-beside-the-other-browsers)); it is where page contents and passwords in a report come from. This browser makes no such image, by any means, and [CR12](#41-the-rules) asks the system to make none either.

**CR8. Nothing from a private window.** When the part that stopped was showing a page of a private window, in any of its tabs, the window makes no crash record and shows no crash line, in that tab or in any other tab that the part was showing: it lets the engine's words and the trace go as they arrive. The tab shows the page "This page stopped working" of the broken-site flow, like any tab, and nothing else happens. A crash record of the browser itself says nothing of any window ([CR2](#41-the-rules)), and is written whichever kinds of window were open. That a private window gets no record at all, and not a record with less in it, is a judgement: the rule can then be said in one sentence and tested by looking for a record.

**CR9. Where a crash record is, and until when.**

- **Of a part that shows a page:** in memory, with the tab or tabs whose page stopped. It is never written to the profile. It ends when the crash line is answered ([CQ4](#61-the-rules)), when the last tab that shows its crash line is closed, when a newer crash takes its place in that tab ([CQ6](#61-the-rules)), or when the browser closes or stops.
- **Of the browser itself:** one small file in the profile, written at the crash. There is one at most: a newer one takes the older one's place. At the next start that is use by a person, the browser reads the file, shows its crash line, and deletes the file once the line is shown; a browser that stops before that finds the file, or a newer one, at its next start. From then on the crash record is in memory like any other, and ends in the same ways. So the file is there from the crash until the start that asks about it, however many starts of another kind lie between ([CR10](#41-the-rules)): a self-check, a run of the headless program, and every start at which a step of the first-run screen is shown and the browser is quit before the step is finished. A person who never starts the browser again leaves it there; it holds what a report holds ([CR2](#41-the-rules)).

Until this flow is built, issue #2797 decides otherwise for CR8 and CR9: a child process leaves a file too, up to five files are kept, and none is written while a private window is open ([when the browser crashes](../../shell.md#when-the-browser-crashes-issue-2797)).

**CR10. Where no crash record is made.** Before the first-run screen is finished, when nothing is written yet ([its rule FR2](../first-run.md#31-the-rules)). While its step 1 is shown again; and a start that shows that step leaves a file from an earlier crash where it is, and shows no crash line until the step is finished, since nothing is written or deleted before ([its rule FR11](../first-run.md#31-the-rules)). This holds for every start with a profile that owes the step, and not only for the first one that showed it. A person who quits at the step, and a browser that stops there, have finished nothing ([its rule FR5](../first-run.md#31-the-rules)): for step 1 shown again, "The next start shows the step again." (FR11), and for the whole screen, "The next start shows the screen again from step 1." ([its rule FN10](../first-run.md#52-the-rules)). So the next start is not use by a person either: it shows the step, makes no crash record, shows no crash line and leaves the file where it is, however often the browser is quit there ([rows 16, 18 and 23 of section 6.3](#63-crash-lines-worked)). In the window's self-check and in automated tests, which run in a throwaway profile ([its rule FR10](../first-run.md#31-the-rules)) and must not stop at a question here either. And in the headless program, which is a tool for scripts: what it prints to its error output when it fails is its own page's to say. None of these starts reads or deletes the file, with one exception: a start that showed the first-run screen, or its step 1 again, reads the file, and deletes it, once that is finished. A self-check and a run of the headless program use a throwaway profile of their own (FR10; [the headless program's page](../../headless.md): "nothing a run does is read from or written to the user's own profile"), show no screen and finish no step. The model lets them start with the person's profile all the same, which is stricter than the browser needs: what that profile owed before, it owes afterwards.

**CR11. No list and no count.** The browser keeps no list of crashes, no count of them, and no mark that a crash was asked about, answered or reported. A crash record that has ended is gone.

**CR12. The system is asked to keep no image of memory.** What the system does at a crash is not this browser's report, and a person will not tell the two apart ([section 4.5](#45-what-the-system-does-by-itself)). The browser asks the system, for each of its processes, to write no image of memory and to make no report of its own, by the means that the system offers. Asking is not enough: on Linux, by the system's own manual, the plain means does not hold where images are handed to a program. So a build has the crash line only when it has been tried, on each system the build is for, that no image is kept ([section 9.2](#92-builds-worked)); the page says what a report holds, and a person would take that for all that leaves the computer.

### 4.2 Paths, cleaned

| A path, as the program holds it | In a report |
| --- | --- |
| `components/script/dom/node.rs` | `components/script/dom/node.rs` |
| `components\script\dom\node.rs` | `components/script/dom/node.rs` |
| `preck\process\tests\windows_lockdown.rs` | `preck/process/tests/windows_lockdown.rs` |
| `ports/servoshell/desktop/app.rs` | `ports/servoshell/desktop/app.rs` |
| `support/android/build.rs` | `support/android/build.rs` |
| `third_party/wpt/tools/x.rs` | `third_party/wpt/tools/x.rs` |
| `./components/./script/dom/node.rs` | `components/script/dom/node.rs` |
| `/home/ana/.cargo/registry/src/index.crates.io-6f17d22bba15001f/tokio-1.38.0/src/runtime/task/harness.rs` | `tokio-1.38.0/src/runtime/task/harness.rs` |
| `C:\Users\ana\.cargo\registry\src\index.crates.io-6f17d22bba15001f\tokio-1.38.0\src\lib.rs` | `tokio-1.38.0/src/lib.rs` |
| `/home/ana/.cargo/registry/src/index.crates.io-6f17d22bba15001f/tokio-1.38.0/src/components/x.rs` | `tokio-1.38.0/src/components/x.rs` |
| `/home/ana/.cargo/git/checkouts/boa-1a2b3c4d5e6f7a8b/4d5e6f7/core/engine/src/vm/mod.rs` | `boa-1a2b3c4d5e6f7a8b/4d5e6f7/core/engine/src/vm/mod.rs` |
| `/rustc/9fc6b43126469e3858e2fe86cafb4f0fd5068869/library/core/src/panicking.rs` | `library/core/src/panicking.rs` |
| `/build/ws/components/script/dom/node.rs` | (a file outside the browser's source) |
| `/home/ana/src/browser/components/layout/flow.rs` | (a file outside the browser's source) |
| `C:\Users\ana\browser\preck\shell\src\app.rs` | (a file outside the browser's source) |
| `/home/support/ana/forks/mylib/src/lib.rs` | (a file outside the browser's source) |
| `C:\Users\preck\Documents\patched\src\lib.rs` | (a file outside the browser's source) |
| `/builds/preck/browser/target/release/build/script-0a1b2c3d4e5f6a7b/out/Bindings/NodeBinding.rs` | (a file outside the browser's source) |
| `/home/ana/registry/src/notes-0123456789abcdef/diary-2024.1.2/january/monday.txt` | (a file outside the browser's source) |
| `/home/ana/.cargo/registry/src/index.crates.io-6f17d22bba15001f/tokio-1.38.1/src/lib.rs` | (a file outside the browser's source) |
| `/home/ana/.cargo/registry/src/index.crates.io-6f17d22bba15001f/README.md` | (a file outside the browser's source) |
| `/home/ana/.cargo/git/checkouts/notes-1a2b3c4d5e6f7a8b/4d5e6f7/private/x.rs` | (a file outside the browser's source) |
| `/home/ana/.cargo/git/checkouts/boa-1a2b3c4d5e6f7a8b/notes.txt` | (a file outside the browser's source) |
| `/home/ana/rustc/9fc6b43126469e3858e2fe86cafb4f0fd5068869/library/core/x.rs` | (a file outside the browser's source) |
| `/rustc/8fc6b43126469e3858e2fe86cafb4f0fd5068869/library/core/src/panicking.rs` | (a file outside the browser's source) |
| `/rustc/9fc6b43126469e3858e2fe86cafb4f0fd5068869/library` | (a file outside the browser's source) |
| `/home/ana/notes/crash.rs` | (a file outside the browser's source) |
| `components` | (a file outside the browser's source) |
| `Components/secret/x.rs` | (a file outside the browser's source) |
| `components/../../home/ana/secret.rs` | (a file outside the browser's source) |
| `components/script/..` | (a file outside the browser's source) |
| `components/script/my file.rs` | (a file outside the browser's source) |
| `D:\guard\hook.cpp` | (a file outside the browser's source) |

The folders of the browser's source are `components`, `ports`, `preck`, `support` and `third_party`. The layouts are the build tool's: `registry/src/`, one folder, and a package's folder with its version; and `git/checkouts/`, a repository's folder, and one folder for the revision. The library's place is `/rustc/`, the compiler's forty digits, and `library`. The two packages, the repository and the compiler of the examples are made up. What follows such a place is kept as it is.

Besides the rows, the model puts 108,000 paths together from their pieces: a beginning (none, a slash, a backslash, a drive, a share), up to two folders before, a layout with each of its pieces right or wrong, up to two folders after, and a file. What each should become is worked out a second time in the examples, from the pieces. The model fails if a row or one of those paths comes out otherwise; if a path is named from anything but a folder of the source at its very front, a package or repository of the build, or the library; if what stands before a package or a repository is kept, in eight forms of what can stand there; if a path of 201 characters is named or one of 200 is not, in each of the three cases; if a path is named that holds one of fifteen characters, in eight places: a space, twelve that cannot be seen (a line break among them), and two that can be seen and are not plain ASCII; if a path that cannot be named in the way that applies to it is named in another; or if, of two packages or repositories in one path, the first is taken.

### 4.3 Threads, by kind

| The name the engine gives a thread | In a report |
| --- | --- |
| `Script#3` | script |
| `StyleThread#2` | style |
| `WW:dedicated` | worker |
| `SWW:shared` | worker |
| `SharedWorkerManager` | worker |
| `ResourceManager` | network |
| `FetchThread` | network |
| `WebStorageManager` | storage |
| `IndexedDBManager` | storage |
| `ClientStorageThread` | storage |
| `CacheStorageThread` | storage |
| `WRRenderBackend` | painting |
| `WRSceneBuilder#1` | painting |
| `WRWorker#1` | painting |
| `PaintTimerThread` | painting |
| `WebGL` | canvas |
| `Canvas` | canvas |
| `SystemFontService` | fonts |
| `GStreamerBackend` | media |
| `Constellation` | tabs and frames |
| `main` | the window |
| `Script#3 https://www.example.org/` | another |
| `BackgroundHangMonitor` | another |
| `anything else` | another |

The names in the left column, but for `main`, are those that [the study of the process split](../process-split.md#31-the-processes) saw running, where the system showed the first fifteen characters of each. `main` is taken here to be the name under which the program knows its first thread; the study saw that thread under the program's name. Four were read in the code of this repository in full: `WW:` with the address of the worker's file (since issue #2009 it is `WW:dedicated`, with no address), `Constellation`, `ResourceManager` and `FetchThread`. Where the study has a name cut short, the full name here is a guess from its beginning, and the list is made from the code when the window is built; a name that it misses is "another", and nothing worse. The model fails if a name of the table is given another kind; if a name with something before it, or after it, or in other capitals, is given a kind other than "another" (but for a worker's, whose name goes on with an address); if a name that ends in a number is taken without one; or if the model's list holds a name that the table lacks.

### 4.4 Crashes, worked

| # | What stops | Where | A crash record? | Kept | The person is asked |
| --- | --- | --- | --- | --- | --- |
| 1 | The part that shows a page stops at a fault it found | a tab of an ordinary window | yes | in memory, with the tab | at once, in that tab |
| 2 | The part that shows a page is ended by the system, or cannot be reached | a tab of an ordinary window | yes: it says that the part was lost, and no more | in memory, with the tab | at once, in that tab |
| 3 | The part that shows a page stops, either way | a tab of a private window | none | nothing | no |
| 4 | One part that was showing pages in two tabs stops | two tabs of an ordinary window | yes: one | in memory, with the two tabs | at once, in both tabs; one answer answers for both |
| 5 | One part that was showing pages in two tabs stops | a tab of an ordinary window and a tab of a private one | none | nothing | no |
| 6 | The part that shows a page could not be started | a tab of an ordinary window | none: nothing has stopped | nothing | no |
| 7 | A part that was showing no tab stops | none | none: the window is told of no tab | nothing | no |
| 8 | The browser itself stops at a fault it found | ordinary windows only | yes | one file in the profile, until the start that asks | at the next start that is use by a person |
| 9 | The browser itself stops at a fault it found | a private window is open as well | yes: it says nothing of any window | one file in the profile, until the start that asks | at the next start that is use by a person |
| 10 | The browser itself is ended by the system, or the power goes | any | none | nothing | no |
| 11 | Any part stops | before the first-run screen is finished | none | nothing | no |
| 12 | Any part stops | while step 1 of the first-run screen is shown again | none | nothing | no |
| 13 | Any part stops | the window's self-check, or an automated test | none | nothing | no |
| 14 | Any part stops | the headless program | none | nothing | no |
| 15 | Any part stops | a build whose reports have nowhere to go | none | nothing | no |

The last row is [CV2](#13-every-word).

### 4.5 What the system does by itself

A crash that the program does not find itself is handled by the system, and what the system keeps can hold everything that this document keeps out. None of this was observed; it is taken from the systems' own documentation and from the engine's code.

| System | What it may do | What the engine's code does today | What CR12 asks |
| --- | --- | --- | --- |
| Windows | "Beginning with Windows Vista, Windows provides crash, non-response, and kernel fault error reporting by default without requiring changes to your application. The report will include minidump and heap dump information if required."[7] It is sent on the person's word to the system, not to the browser: "WER sends the report to Microsoft (Watson Server) if the user consented."[7] | Nothing. [The design of the Windows lockdown](../process-lockdown-windows.md) gives each content process a job with "no dialogue when it crashes"; what that does to the system's report was not looked at | That the browser be taken out of it: "To exclude your application from Windows error reporting, use the WerAddExcludedApplication function."[7] That function "Adds the specified application to the list of applications that are to be excluded from Windows Error Reporting (WER)."[8] Whether it holds for every process of the browser has to be tried |
| Linux | A signal can leave a core file, "a file containing an image of the process's memory at the time of termination".[9] A system can be set to hand such files to a program | The engine's own window lets the signal through again after printing a trace, so that a core file can be written | A limit of nought: "A process can set its soft RLIMIT_CORE resource limit to place an upper limit on the size of the core dump file".[9] The same page says that this limit "is not enforced for core dumps that are piped to a program via this mechanism."[9] So the limit alone is not enough, and what is has to be found |
| macOS | Not looked at | The same as on Linux | Not established |

## 5. What a report holds

### 5.1 The parts of a report

| Part | In the report | Its line | Where the browser has it from |
| --- | --- | --- | --- |
| What kind of report it is | always | A crash of the browser | That the page was opened from a crash line |
| Which part of the browser stopped | always | What stopped: {part} | Which process stopped: the one that the engine named, or the first process itself |
| How it stopped | always | How it stopped: {how} | Whether the stopping process left a trace |
| What the person was doing | only if the person writes one | Description: {description} | What the person types, as one line of at most 1,000 characters |
| The browser's version and the kind of computer | always | Browser: version {version}, {platform} | The running browser. The kind of computer is the one a download of an update names (own requests, request O3) |
| The kind of thread that stopped | only for a fault that the program found | Thread: {thread} | The kind of the thread that stopped, from the list of section 4.3 |
| The place in the program's source | only where the place is known and can be named | Where: {file}, line {line} | The file and the line of the program's source at which it stopped, cleaned as section 4.2 shows |
| The steps before it | only for a fault that the program found | Steps before it: {count} | The functions of the program that were at work, the newest first, one line for each or for a run of them outside the browser's code: sixty lines at most, and then how many more there were |

A report is a text of plain lines in this order, as [rule NR2 of the broken-site flow](broken-site.md#91-the-rules) has it for a report of a site: the first line says what kind of report it is, and each line after it begins with what it is. The lines of the steps follow their line, one to a line and set in. A report has no part that a person cannot read: no file, no picture, no image of memory. The kind of computer is in it because a fault is often on one system only.

Nothing in a report is chosen by a tick. A report of a site has five parts that the person may add; a crash report has none, because everything that could be added is in [section 5.3](#53-never-in-a-report). What the person may add is their own words.

### 5.2 Reports, worked

**Report A.** A part that shows a page stopped at a fault it found. The trace had eight steps: two that follow each other were in another program's file and are one line, and the last was in a file of the system. The number after "Steps before it" is the number of lines.

```text
A crash of the browser
What stopped: the part that shows a page
How it stopped: by itself, at a fault it found
Browser: version 1.4.2, windows-x86_64
Thread: script
Where: components/script/dom/node.rs, line 2231
Steps before it: 7
  core::panicking::panic_bounds_check (library/core/src/panicking.rs:280)
  script::dom::node::Node::insert (components/script/dom/node.rs:2231)
  script::dom::servoparser::ServoParser::do_parse_sync (components/script/dom/servoparser/mod.rs:512)
  (outside this browser's own code)
  tokio::runtime::task::harness::Harness<T,S>::poll (tokio-1.38.0/src/runtime/task/harness.rs:153)
  script::script_thread::ScriptThread::handle_msgs (components/script/script_thread.rs:1407)
  (outside this browser's own code)
```

**Report B.** A part that shows a page was lost. This is the shortest report there is.

```text
A crash of the browser
What stopped: the part that shows a page
How it stopped: it was ended or lost, and no more is known
Browser: version 1.4.2, windows-x86_64
```

**Report C.** The browser itself stopped, in a build that holds no names, and the person wrote two lines about it, which are one line in the report.

```text
A crash of the browser
What stopped: the browser itself
How it stopped: by itself, at a fault it found
Description: I had a video running in one tab and opened Settings.
Browser: version 1.4.2, windows-x86_64
Thread: painting
Steps before it: 5
  (preck-shell, at 1715772)
  (preck-shell, at 1716004)
  (outside this browser's own code)
  (preck-shell, at 88120)
  (outside this browser's own code)
```

A step becomes one of five lines:

| What is known of a step | Its line in the report |
| --- | --- |
| It is in a file of the browser's package, and its name, its file and its line are known | `script::dom::node::Node::insert (components/script/dom/node.rs:2231)` |
| The same, and its file cannot be named or its line is not known | `script::dom::node::Node::insert` |
| It is in a file of the browser's package and has no name there, and where it is in that file is known | `(preck-shell, at 1715772)` |
| It is in a file of the browser's package, and neither is known | `(a step of this browser that has no name)` |
| It is in any other file | `(outside this browser's own code)` |

The last three lines of a report whose trace had 63 steps:

```text
  layout::flow::Flow::place_59 (components/layout/flow.rs:158)
  layout::flow::Flow::place_60 (components/layout/flow.rs:159)
  and 3 more that are not listed
```

### 5.3 Never in a report

| Never in a report | Where the browser could have had it from | Planted in the model as | What keeps it out | In any of the 1620 reports and records built |
| --- | --- | --- | --- | --- |
| The engine's own words about the fault | The engine hands them to the window with every crash | words | The window does not keep them and no record has a place for them (CR3) | no |
| The address of the page, of any other tab, or of anything in the history | The window knows the address of every tab | address, otherTabs, history | A record is made from the trace alone (CR2) | no |
| The title of the page, and anything of its content | The window knows the title; the content is in the memory of the part that stopped | title, memory | No memory is read (CR7) | no |
| What was typed into the address field or into a page, and what a form held | They are in memory at the moment of the crash | typed, form, password | No memory is read (CR7) | no |
| Cookies and other site data | They are in the profile, and in memory | cookies | The same | no |
| An image of memory, and what the processor held | The reporter of another browser collects them[2] | memory, registers | None is made (CR7), and the system is asked to make none (CR12) | no |
| The name the engine gave the thread | The name of a worker's thread holds the address of the worker's file | thread | A thread is named by its kind (CR4) | no |
| A folder or a name of the computer the program was built on | The program holds the paths of its source as they were when it was built | place, frames | A path is named only where it begins at a place that the build knows (CR5) | no |
| Other programs on the computer | A step of the trace can be in another program's file | frames, programs | Such a step is not named (CR6) | no |
| The profile's folder, the computer's name, the person's name on the computer | The running program knows them | profile, computer, user | A record is made from the trace alone (CR2) | no |
| A number of the copy, of the person or of the computer; the day of installing | The reports of another browser hold a field by which the crashes of one user can be told[3] | copy, installed | There is none to send (CR2) | no |
| When the crash was, and for how long the browser had run | The clock | crashed, running | A record holds no time (CR2) | no |
| The language, the graphics card, the settings, the protection mode | The running program knows them | language, graphics, settings | A record is made from the trace alone (CR2) | no |
| How many crashes there have been | It would have to be counted | crashes | No count is kept (CR11) | no |
| Anything from a private window | A part that shows a page of a private window can stop like any other | (the whole record) | No record is made (CR8) | no |

The third column names the values of the model's crash in which a word was planted. 1,620 crash records and reports were built from that crash: each of the two parts with six names of threads, ten places, five traces and three descriptions, less the 180 in which the browser itself would have stopped without a trace, which leave no crash record ([CR1](#41-the-rules)). For each of them the model compares the whole report, line for line, with the report as the examples write it out, and fails if a planted word is in the crash record or in the report; if a line holds a line break or a character that cannot be seen; or if the crash record has an entry that the report has no line for. One of the traces holds a function's name with a line break in it that goes on like a line of a report, a name with a character that turns the text round, a file of the package written with a folder before it, and a step that is no step at all. Among the places are a path with such a line break, a path to the browser's own source under a person's folder, paths that run through folders which are merely called `registry` and `support`, and lines that are no whole number. One of the descriptions has a line break that goes on like a line of a report. The shortest of the reports has four lines and the longest fifteen.

### 5.4 Beside the other browsers

| Question | What others say | Ours |
| --- | --- | --- |
| Is sending on from the start? | Mozilla's server documentation: "Sending crash reports is off by default."[2] On its first-run screen, "Automatically send crash reports" is not ticked (seen). Brave's first-run screen has a ticked box, "Send diagnostic reports if you experience a crash or freeze." (seen); its policy says "You can choose whether to send us these reports."[5] Vivaldi's switch is off (seen). Mozilla's Android browser: "Crash reports are never automatically sent."[14] The makers of Mullvad Browser say that "Telemetry and crash reporting are entirely disabled in the browser at compile time." (source 61 of [the evidence of the UX direction](evidence.md)) | There is nothing to turn on: a crash that left a crash record is asked about, and no answer is kept ([CQ2, CQ5](#61-the-rules)) |
| Is the report shown first? | Firefox's reporter has a button: "Details…: Will open the Report Contents window, where you can view the technical details of the crash."[1] | Always, in full, before anything can be done with it ([CP2](#71-the-rules)) |
| Does it hold memory? | Mozilla's reporter "collects information about the crash (stack, register contents, bits of heap) and generates a minidump".[2] Chrome's help lists "Memory related to the crash, which may include page contents, payment information and passwords".[4] | None ([CR7](#41-the-rules)) |
| Does it hold the page's address? | Firefox asks: "Include the address of the page I was on: When checked, the information you send to Mozilla will include the web page you visited before the crash."[1] Chrome's list has "The web page that you were visiting at the time of the crash".[4] Vivaldi's note says "Crash reports include the most recently visited webpage." (seen) | Never ([CR2](#41-the-rules)). A person who wants the makers to know the site can write it, or make a report of the site, which is another thing |
| What else? | Chrome: "Extensions that you have installed".[4] Mozilla's reports list the files loaded into the program ([CR6](#41-the-rules)) | The version and the kind of computer |
| Can two reports of one person be joined? | Mozilla's documentation, on a page that it marks as possibly outdated: "There are no fields that uniquely identify the user that a crash report came from, but if you want to know if multiple crashes come from a single user the “Install Time” field is a good choice."[3] | No value is the same in two reports of one copy that is not the same for every copy ([CR2](#41-the-rules)); for a copy that someone built themselves, see [section 18](#18-assumptions-and-limits). Posts of one account are joined by its name ([section 8.3](#83-who-is-left-out)) |
| Who can read it, and where is it kept? | Mozilla: "Some fields, such as “URL” and “Email Address”, are privacy-sensitive and are only visible to users with minidump access."[3] Of the comment box: "The comments you post may be read by anyone."[1] Brave: "We use a service called Backtrace.io to store the reports."[5] | Everyone, if the person posts it: the form is public, and the page says so first ([CW1](#81-the-rules)) |
| How long is it kept? | A comment in Mozilla's bug tracker, which the page shows as eleven years old: "We have a data retention policy for Socorro. For both privacy reasons and data storage reasons, we do not keep crashes available for more than 6 months."[6] | A post: until it is deleted ([CW5](#81-the-rules)). For a receiver, the rule is 90 days ([CH6](#91-the-rules)) |
| Is there a number for a report? | Firefox keeps one for each report it sent: "The submitted folder contains text files for each crash report submitted, with each file containing a crash report ID."[1] | Not today. For a receiver, one for each report, kept so that the report can be deleted ([CH3, CH7](#91-the-rules)) |

## 6. The question

### 6.1 The rules

**CQ1. Asked at the time of the crash.** When a part that shows a page stops and leaves a crash record, the crash line appears at once in each tab whose page it was showing, while that tab is in front. When the browser itself stopped at a fault it found, the crash line appears at the next start that is use by a person, once the browser has its windows and its tabs are back ([rule EG2 of settings](settings.md#51-general)), in the tab that is in front, if that is a tab of an ordinary window, and otherwise in the first tab of an ordinary window; it is never put into a tab of a private window. (The model has no windows and takes the first ordinary tab.) [Section 5.12 of the UX direction](../ux-direction.md#512-updates-and-attention) has the second case in its list of the times the browser speaks first; the first is new with the process split, and [follow-up 8](#17-proposed-follow-ups) proposes it for that list.

**CQ2. Never in advance, and never by a setting.** There is no switch for crash reports in Settings, no step and no tick on the first-run screen, no question on the welcome page, no step in an installer, and no entry for them in [the file for every account](settings.md#8-one-file-for-every-account). Accepting the terms is not an answer to this question, and neither is having been shown the privacy notice: [rule FR11 of the first-run screen](../first-run.md#31-the-rules) says that "A changed notice never turns a sending on by itself." and that "Describing it in a new notice is not asking." What a crash report is, is said where the question is asked, in words of its own.

**CQ3. One line, a question, and two buttons.** The crash line says what happened in one sentence, asks, and says what looking does: "Do you want to see a report of the crash? Looking at it sends nothing." The buttons are "See the report" and "No". No button of the line sends anything; whatever a later build may do with a report, the way to it leads over the page that shows it ([CH2](#91-the-rules)). The question of the UX direction, "Send a report of this crash?", is not asked, since nothing is sent.

**CQ4. Nothing happens by accident, and "No" is final.** The crash line does not take focus when it appears, so no key that a person was about to press answers it ([CK2](#111-the-rules)), and Escape never answers it ([CK3](#111-the-rules)). It has no time limit and no default. "No" is one press, as easy as the other button ([principle 7 of the UX direction](../ux-direction.md#51-principles)); it closes the line and ends the crash record. One crash is asked about once: nothing brings its line back.

**CQ5. No answer is remembered.** There is no "always", no "never" and no "do not ask again". The next crash is asked about as if it were the first. A browser that stops often will ask often; the line is built to be passed over, and whether that is enough is for the usability test ([follow-up 10](#17-proposed-follow-ups)). That there is no way to silence the question is a judgement, and [note 6 of section 16](#16-for-the-owner-and-for-the-legal-counsel) puts it to the owner.

**CQ6. One crash, one question.** A part that was showing pages in several tabs stops once and leaves one crash record; its crash line is in each of those tabs, and an answer in one of them answers for all. When a part stops in a tab that still shows the crash line of an earlier crash, the newer crash takes the older one's place there, and the older crash record ends if no other tab asks about it. That holds too where the earlier line was about a crash of the browser itself.

**CQ7. The crash line stays through "Try again".** It goes when it is answered, when its tab is closed and when the browser closes. It does not go when the tab is loaded again or sent elsewhere, and it does not move with the page. The lines of the broken-site flow go with their document ([its rule NM5](broken-site.md#41-the-rules)); this one does not, because "Try again" is what a person presses first, and the question would be gone before it was read. Its sentence is true of the tab whatever the tab shows now.

**CQ8. A line of its own, and it hides no other line.** The crash line is built as [rule NM3 of the broken-site flow](broken-site.md#41-the-rules) builds its line: between the toolbar and the page, for one tab, with no icon that carries meaning, no colour that carries meaning and no animation, and a sentence that wraps onto as many rows as it needs and is never cut. Where a tab would show a line of that flow as well, both are shown, the crash line above: a crash line that is left unanswered must not keep a person from learning that a site refuses the browser or that a video cannot play. There are two lines at most, each of as many rows as its sentence needs, since that flow shows one line at a time ([its rule NM4](broken-site.md#41-the-rules)). Two lines take room from the page, and in a small window much of it; whether the crash line's sentence can be shorter is for the usability test ([follow-up 10](#17-proposed-follow-ups)). [Follow-up 4](#17-proposed-follow-ups) proposes that its rules say so.

**CQ9. The page of the stopped tab says what stopped, and asks nothing.** [The broken-site flow](broken-site.md#52-the-pages) gives the page "This page stopped working" two sentences about what happened, a line of advice and two buttons, "Try again" and "Report this site"; [its rule NR12](broken-site.md#91-the-rules) keeps the two reports apart. That stands: the page has none of the engine's words, no trace and no question. The crash line is the window's, above the page, and it is the only place where a crash is asked about. In one thing the two do not agree yet: that page's advice for a crash that comes back is a report of the site, which is public, and the crash report page takes the same sign for a possible security problem ([CP5](#71-the-rules)). [Follow-up 4](#17-proposed-follow-ups) has it.

### 6.2 The crash line, drawn

When a part that shows a page has stopped:

```text
+------------------------------------------------------------------------------+
| A part of this browser stopped while it was        [ See the report ] [ No ] |
| showing a page in this tab. Do you want to see a                             |
| report of the crash? Looking at it sends nothing.                            |
+------------------------------------------------------------------------------+
```

At the next start that is use by a person, after the browser itself stopped:

```text
+------------------------------------------------------------------------------+
| Before this start, this browser stopped by         [ See the report ] [ No ] |
| itself. Do you want to see a report of the crash?                            |
| Looking at it sends nothing.                                                 |
+------------------------------------------------------------------------------+
```

The line after a start says "Before this start", and not "the last time it ran": a self-check, a run of the headless program, or a start that was quit at a step of the first-run screen may lie between the crash and the start that asks.

### 6.3 Crash lines, worked

A browser with three tabs: a and b in an ordinary window, a in front, p in a private one.

| # | What happens, in order | Tabs that show a crash line afterwards | Crash records in memory | A crash record in the profile | Sent |
| --- | --- | --- | --- | --- | --- |
| 1 | The part that shows tab a stops | a | 1 | no | nothing |
| 2 | The same, and then "Try again" on the page | a | 1 | no | nothing |
| 3 | The same, and then "No" | none | 0 | no | nothing |
| 4 | The same, and then "See the report" | none | 0 | no | nothing |
| 5 | One part that shows tabs a and b stops | a, b | 1 | no | nothing |
| 6 | The same, and then "No" in tab b | none | 0 | no | nothing |
| 7 | The same, and then tab b is closed | a | 1 | no | nothing |
| 8 | The part that shows tab a stops, and stops again after "Try again" | a | 1 | no | nothing |
| 9 | The part that shows tab a stops, and tab a is closed | none | 0 | no | nothing |
| 10 | The part that shows tab a stops; the browser is closed and started again | none | 0 | no | nothing |
| 11 | The part that shows tab p, in a private window, stops | none | 0 | no | nothing |
| 12 | The browser itself stops | none | 0 | yes | nothing |
| 13 | The same, and the browser is started again | a | 1 | no | nothing |
| 14 | The same, and then "No" | none | 0 | no | nothing |
| 15 | The browser itself stops; it is started, the line is left unanswered, and it is closed and started again | none | 0 | no | nothing |
| 16 | The browser itself stops; at the next start step 1 of the first-run screen is shown again | none | 0 | yes | nothing |
| 17 | The same, and the step is finished | a | 1 | no | nothing |
| 18 | The same as row 16, and the browser is closed at that step and started again: the step is shown again | none | 0 | yes | nothing |
| 19 | The browser itself stops; the next start is the window's self-check | none | 0 | yes | nothing |
| 20 | The browser itself stops, is started, and stops again before the line is answered | none | 0 | yes | nothing |
| 21 | The part that shows tab a stops; then the browser itself is ended by the system, and is started again | none | 0 | no | nothing |
| 22 | The browser itself stops and is started again; then the part that shows tab a stops | a | 1 | no | nothing |
| 23 | The same as row 18, and the step is then finished | a | 1 | no | nothing |

Rows 16 to 18 and 23 are one profile that owes step 1 again: the step is shown, the browser is closed there and started again, and only the start in which the step is finished shows the crash line. A start of which nothing more is said is use by a person only where no step is owed; in row 18 it is the step again.

Beyond these rows, the model walks every run of up to four events out of twenty, from five states, in a build with the public form and in one without: 226,818 steps. The events are seven crashes, "Try again", each of the two answers in each of the two ordinary tabs, closing a tab, closing the browser, the five kinds of start, and finishing a step of the first-run screen. After each step it fails if anything was sent; if what is kept holds a planted word; if a crash record is held that no tab asks about, or a tab asks about one that is gone; if a tab of a private window shows a crash line; if one crash was asked about twice; if a browser that does not run holds a crash record in memory, a page or a private window; if the file is anything but the record of a fault of the browser itself; if the file is still in the profile after a start that is use by a person, or is touched by any other start before a step of the first-run screen is finished in it, by an answer, by a closed tab or by closing the browser; if a crash that should leave nothing changed anything; if a crash of a page did not ask once, in each of its tabs; or if "Try again" changed anything. The walk keeps its own count of the step that the profile owes, and fails if the model's differs from it after any step; if a start is use by a person while a step is owed; if a start shows a step that is not the one owed; or if the model lets a profile that owes one of the two steps be started at the other.

A further 1,200 runs are put together from their pieces for a step that is owed, and what has to hold in each is worked out from the pieces and not read from the model. The pieces are the two steps; five builds; a file in the profile or none; two tabs or none; something sent earlier or nothing; which of five ways of leaving the step comes first (closed, stopped at a fault of each of two threads, ended by the system, stopped with no step in its trace); and which of three things comes first between two starts (nothing, a self-check, a run of the headless program). That is 2 × 5 × 2 × 2 × 2 × 5 × 3 runs. In each run the browser is started at the step, left and started again six times, in each of the five ways in turn, with a self-check before two of those starts and a run of the headless program before two; and each start is said in six ways that name no kind of start or name use by a person, each of which is use by a person with a profile that owes nothing. The model fails if any of those starts is use by a person, reads or deletes the file, shows a crash line, opens a tab or ends what is owed; if a crash of a page at the step leaves anything; if the profile can be started at the other step; if a self-check or a headless run finishes the step; or if finishing the step at the end does not read the file, delete it and show its one crash line where the build can ask.

## 7. The crash report page

### 7.1 The rules

**CP1. One way in, and it sends nothing.** "See the report" opens the crash report page in a new tab beside the tab it came from, in the same window, and the crash line goes. Opening the page causes no request. The page can also be opened by its address; it then has no crash to show and says so, since the browser keeps no list of crashes ([CR11](#41-the-rules)).

**CP2. The text on the page is the report, whole.** The page shows the report in a field that can be read and selected and not typed into. "Copy the report" copies exactly that text, and nothing is added or left out on the way. After the press the page says "Copied. Nothing was sent." under the button; when what the person writes then changes the report's text, the sentence goes, since it is no longer true of the text on the page, and it does not come back by itself.

**CP3. The person may say what they were doing, in one line.** It is not asked for. What is written is made one line of at most 1,000 characters in the way that [rule NR7 of the broken-site flow](broken-site.md#91-the-rules) has it, so that it cannot bring a line of its own into the report. Under the field stands that flow's sentence about leaving out what is private. The browser puts nothing into this line.

**CP4. Nothing to tick.** The page has no tick and no choice. A report of a site lets a person add the address of the page; this page does not, and has no field for one.

**CP5. Three buttons, each with its sentence before it.** "Copy the report". "Open the public form", under the broken-site flow's sentence that the form needs an account and that a post can be read by everyone, and a sentence of this document's on how long a post stays and how it is deleted ([CW5](#81-the-rules)). "Open the private form", under a sentence that says when to use it: a crash that a page can bring about whenever it likes may be a security problem, and [the security policy](../../../SECURITY.md) asks that such a thing be reported privately. A person cannot always tell; the sentence gives the one sign that they can see, that the crash comes back with a certain page.

**CP6. Closing the page ends it.** The crash record ended when the page was opened ([CR9](#41-the-rules)); the page holds the report while it is open, and nothing holds it afterwards. Closing one such page closes no other. A crash report page is not among the tabs that come back when the browser starts again, and the command that opens a closed tab again does not bring it back: there is nothing left to show. [The specification of tabs](tabs.md#2-what-we-do-and-why) has rules for both: its rule TB11 writes down only the tabs that show a page of the web, and its rule TB8 says that a page that is the window's own "is not kept" among the closed tabs, and names the report and the welcome page. At `441977c763` the window keeps the page of settings among them all the same (`closed_address` in `preck/shell/src/tab.rs`), so the crash report page has to be left out by name ([follow-up 17](#17-proposed-follow-ups)). A person who closes the page by a slip has lost the report; that is the price of keeping no copy, and [section 18](#18-assumptions-and-limits) names it.

**CP7. No site, and no way from one report to the other.** The page names no site and offers no report of a site. The report page of the broken-site flow offers no crash report: its rule NR12 says that "The question after a crash does not offer a report of a site, and the report page does not offer to send a crash." Agreeing to one is never agreeing to the other. The two pages share words, so that a person who knows one knows the other ([section 13.2](#132-words-taken-from-the-broken-site-flow)); they share no state.

**CP8. The page says what a report is.** Its second paragraph says that the report names the part of the browser's own program that stopped, and that the browser puts no address into it, nothing of any page, and nothing that tells the person or the computer from anyone else. That paragraph is a claim, and is shipped only while tests CT1 and CT2 pass ([CV1](#13-every-word)).

### 7.2 The page, drawn

As it opens from the crash line of [section 6.2](#62-the-crash-line-drawn), for report A.

```text
+------------------------------------------------------------------------------+
| A report of a crash                                                          |
|                                                                              |
| Nothing on this page is sent anywhere. This is what this browser kept of the |
| crash. You can copy it and post it yourself in a public form.                |
| The report names the part of this browser's own program that stopped. This   |
| browser puts no address into it, nothing of any page, and nothing that tells |
| you or this computer from anyone else.                                       |
|                                                                              |
| Say what you were doing, if you like                                         |
|   [                                                                        ] |
|   Leave out passwords, names and anything else that is private: the form is  |
|   public.                                                                    |
|                                                                              |
| The report, in full                                                          |
|   : A crash of the browser                                                   |
|   : What stopped: the part that shows a page                                 |
|   : How it stopped: by itself, at a fault it found                           |
|   : Browser: version 1.4.2, windows-x86_64                                   |
|   : Thread: script                                                           |
|   : Where: components/script/dom/node.rs, line 2231                          |
|   : Steps before it: 7                                                       |
|   :   core::panicking::panic_bounds_check                                    |
|   :   (library/core/src/panicking.rs:280)                                    |
|   :   script::dom::node::Node::insert (components/script/dom/node.rs:2231)   |
|   :   script::dom::servoparser::ServoParser::do_parse_sync                   |
|   :   (components/script/dom/servoparser/mod.rs:512)                         |
|   :   (outside this browser's own code)                                      |
|   :   tokio::runtime::task::harness::Harness<T,S>::poll                      |
|   :   (tokio-1.38.0/src/runtime/task/harness.rs:153)                         |
|   :   script::script_thread::ScriptThread::handle_msgs                       |
|   :   (components/script/script_thread.rs:1407)                              |
|   :   (outside this browser's own code)                                      |
|   This is everything. Nothing is added when you copy it, and this browser    |
|   keeps no copy.                                                             |
| [ Copy the report ]                                                          |
|   This opens a page of code.example in a new tab, and sends it nothing of    |
|   the report. To post there you need an account with it. What you post can   |
|   be read by everyone, under your account's name.                            |
|   A post stays in the public form until it is deleted. If you want yours     |
|   deleted, say so in a comment under it, and the makers delete it.           |
| [ Open the public form ]                                                     |
|   If the crash comes back every time you open a certain page, it may be a    |
|   security problem. Then do not post the report in the public form, where    |
|   everyone can read it. Report it in the private form. That form is another  |
|   page of code.example: it opens in a new tab, and it needs an account with  |
|   it too.                                                                    |
| [ Open the private form ]                                                    |
+------------------------------------------------------------------------------+
```

For a part that was lost, with a description.

```text
+------------------------------------------------------------------------------+
| A report of a crash                                                          |
|                                                                              |
| Nothing on this page is sent anywhere. This is what this browser kept of the |
| crash. You can copy it and post it yourself in a public form.                |
| The report names the part of this browser's own program that stopped. This   |
| browser puts no address into it, nothing of any page, and nothing that tells |
| you or this computer from anyone else.                                       |
|                                                                              |
| Say what you were doing, if you like                                         |
|   [ I had just opened a long page.                                         ] |
|   Leave out passwords, names and anything else that is private: the form is  |
|   public.                                                                    |
|                                                                              |
| The report, in full                                                          |
|   : A crash of the browser                                                   |
|   : What stopped: the part that shows a page                                 |
|   : How it stopped: it was ended or lost, and no more is known               |
|   : Description: I had just opened a long page.                              |
|   : Browser: version 1.4.2, windows-x86_64                                   |
|   This is everything. Nothing is added when you copy it, and this browser    |
|   keeps no copy.                                                             |
| [ Copy the report ]                                                          |
|   This opens a page of code.example in a new tab, and sends it nothing of    |
|   the report. To post there you need an account with it. What you post can   |
|   be read by everyone, under your account's name.                            |
|   A post stays in the public form until it is deleted. If you want yours     |
|   deleted, say so in a comment under it, and the makers delete it.           |
| [ Open the public form ]                                                     |
|   If the crash comes back every time you open a certain page, it may be a    |
|   security problem. Then do not post the report in the public form, where    |
|   everyone can read it. Report it in the private form. That form is another  |
|   page of code.example: it opens in a new tab, and it needs an account with  |
|   it too.                                                                    |
| [ Open the private form ]                                                    |
+------------------------------------------------------------------------------+
```

The same page after "Copy the report".

```text
+------------------------------------------------------------------------------+
| A report of a crash                                                          |
|                                                                              |
| Nothing on this page is sent anywhere. This is what this browser kept of the |
| crash. You can copy it and post it yourself in a public form.                |
| The report names the part of this browser's own program that stopped. This   |
| browser puts no address into it, nothing of any page, and nothing that tells |
| you or this computer from anyone else.                                       |
|                                                                              |
| Say what you were doing, if you like                                         |
|   [ I had just opened a long page.                                         ] |
|   Leave out passwords, names and anything else that is private: the form is  |
|   public.                                                                    |
|                                                                              |
| The report, in full                                                          |
|   : A crash of the browser                                                   |
|   : What stopped: the part that shows a page                                 |
|   : How it stopped: it was ended or lost, and no more is known               |
|   : Description: I had just opened a long page.                              |
|   : Browser: version 1.4.2, windows-x86_64                                   |
|   This is everything. Nothing is added when you copy it, and this browser    |
|   keeps no copy.                                                             |
| [ Copy the report ]                                                          |
|   Copied. Nothing was sent.                                                  |
|   This opens a page of code.example in a new tab, and sends it nothing of    |
|   the report. To post there you need an account with it. What you post can   |
|   be read by everyone, under your account's name.                            |
|   A post stays in the public form until it is deleted. If you want yours     |
|   deleted, say so in a comment under it, and the makers delete it.           |
| [ Open the public form ]                                                     |
|   If the crash comes back every time you open a certain page, it may be a    |
|   security problem. Then do not post the report in the public form, where    |
|   everyone can read it. Report it in the private form. That form is another  |
|   page of code.example: it opens in a new tab, and it needs an account with  |
|   it too.                                                                    |
| [ Open the private form ]                                                    |
+------------------------------------------------------------------------------+
```

Opened by its address.

```text
+------------------------------------------------------------------------------+
| There is no crash to report here                                             |
|                                                                              |
| After a crash, this browser asks whether you want to see a report of it. It  |
| keeps no list of crashes.                                                    |
+------------------------------------------------------------------------------+
```

In the drawings `code.example` stands for the host of the two forms. The model reads each drawing back: it fails if a row leaves the frame, if a sentence, a button or a line of the report is missing or out of its order, if the report of the first drawing is not drawn row for row as the examples write it, if a long line of a report or a long description is cut, or if the text that is copied is not the text that is drawn.

## 8. Where a report goes today

### 8.1 The rules

**CW1. Nothing leaves the browser by itself, and no crash report leaves it at all.** A crash, the crash line, "No", "See the report", writing, selecting and copying send nothing to anyone. Two buttons of the page cause a request, each for the page that the button names, in a new tab: "Open the public form" and "Open the private form". [Section 8.2](#82-what-each-act-sends) is the whole list, and test [CT4](#14-tests) watches for anything else.

**CW2. The forms are the broken-site flow's, at its addresses.** The two addresses are constants of [its rule NW2](broken-site.md#101-the-rules): one host, with encryption. This document adds no address and no host. The pages that open are pages like any other ([its rule NW6](broken-site.md#101-the-rules)).

**CW3. The address of a form holds nothing of the report.** The button opens the bare form, and the person pastes, for the reasons of [its rule NW3](broken-site.md#101-the-rules). What reaches the service is what the person posts, when they post it.

**CW4. A crash report is not an own request.** It is not one of the three requests of [own requests](../own-requests.md#32-the-three-own-requests), it does not go through the door of [its rule UR2](../own-requests.md#4-the-rules-about-the-list), and it never rides on a check. A crash changes no byte of those requests: no mark, no count, no other moment. [Its rule UW7](../own-requests.md#71-the-rules) already says that a crash sets off no check.

**CW5. A post stays until it is deleted, and the makers delete it when its writer asks.** The browser cannot delete what a person has posted on another's service. The service that hosts the repository today lets an account change what it posted, and take earlier wordings out of what is shown: "Comment authors and anyone with write access to a repository can delete sensitive information from a comment's edit history."[11] Deleting a post whole is for those who run the repository: "People with admin permissions in a repository can permanently delete an issue from a repository."[10] So the page says before the button: "A post stays in the public form until it is deleted. If you want yours deleted, say so in a comment under it, and the makers delete it." That sentence is a promise on the makers' behalf. A build has the crash line only when someone is named who keeps it ([section 9.2](#92-builds-worked), [note 2 of section 16](#16-for-the-owner-and-for-the-legal-counsel)). How soon, and what the service itself keeps afterwards, are not known to this document ([questions 5 and 6](#16-for-the-owner-and-for-the-legal-counsel)).

### 8.2 What each act sends

| Act | A request? | To | The address | What of the report is in it |
| --- | --- | --- | --- | --- |
| A part of the browser stops | none. The crash record is made and kept as section 4 says |  |  |  |
| The crash line is shown | none |  |  |  |
| Press "No" | none. The crash record is dropped |  |  |  |
| Press "See the report" | none. The crash report page opens in a new tab |  |  |  |
| Write what you were doing | none |  |  |  |
| Select text of the report | none |  |  |  |
| Press "Copy the report" | none. The report's text is put on the clipboard of this computer |  |  |  |
| Press "Open the public form" | yes | `code.example` | `https://code.example/browser/reports/new` | nothing |
| Press "Open the private form" | yes | `code.example` | `https://code.example/browser/security/report` | nothing |
| Close the crash report page | none. Nothing of the crash is kept |  |  |  |
| Start the browser after it stopped by itself | none. At a start that is use by a person the crash line is shown, if a crash record was kept; any other start shows none and leaves the file |  |  |  |
| The next check for updates or for the blocker's lists | as ever. The same requests as before the crash: a crash changes no byte of them and sets off none |  |  |  |

The addresses are made up; they are the ones of the broken-site flow. The model compares the table with the table as the examples write it out, and carries the acts of the page out in every order of two: it fails if any act but the two buttons sends something; if a button asks for another address than the one written for it in the examples, or sends a field or a body with it; if an address has a user name, a password or a part after a `?` or a `#`; or if the two are not on one host with encryption. The page has no other act: the model refuses one called "send".

### 8.3 Who is left out

[Section 10.3 of the broken-site flow](broken-site.md#103-who-is-left-out) says of this way of reporting that it asks for an account with a service that a person may not use, and for a post under that account's name that everyone can read. That holds here too, and its severity is the same: major. A crash report names no site, so it gives away less than a report of a site; it still says, under a name, that this person uses this browser. The remedy is a receiver of the makers, which needs neither an account nor a public post, and which [section 9](#9-a-button-that-sends) keeps for a later change.

## 9. A button that sends

There is none, and this document does not specify one. An earlier draft of this section had the screens, the words and the request of a build with a receiver. They were taken out before this document was first shown to anyone: nothing of them can be built or tried today, and a second reader of the model found most of its holes there, among them a sending whose answer was lost and whose report nobody could then delete. What follows are the rules that such a button has to keep. They are here because the issue asks where a report goes, how long it is kept and how a person has it deleted, and because the questions for the legal counsel need something to be about.

### 9.1 The rules

**CH1. A button that sends is a change to this document first.** Before any build sends a crash report, this document gains: the name of the receiver; the screens and every word of them, drawn and listed like the rest; the request as it is sent; and a model of all three that has been broken on purpose like the model of today's screens. Besides that, the owner has supplied facts C8 to C12 of [section 10](#10-the-facts-for-the-privacy-notice); the questions of [section 16](#16-for-the-owner-and-for-the-legal-counsel) have written answers, question 1 from a qualified lawyer; the privacy notice has its part on crash reports, compared with the facts in the way of [section 11.4 of own requests](../own-requests.md#114-how-the-comparison-is-made); the text that stands with the button is written by the people who write the notice, and not by the people who write the screens; and the receiver has been gone through, point by point, as CH5 and CH6 ask. Until then a build with such a button does not go out ([section 9.2](#92-builds-worked)). [Rule NW8 of the broken-site flow](broken-site.md#101-the-rules) asks the like of a button that would send a report of a site.

**CH2. The yes is a press on the page, under the report, for that one report.** Never on the crash line, never in advance, never for the next crash as well. The page shows, after the report's text, who receives the report and in which country, what the receiver sees of the connection, how long the report is kept and how it is deleted; then a button that sends and a button that does not. Neither is a default, and neither has a colour that the other lacks. The button that does not send leaves the page and the report on it, so that the person can still copy the report or post it: saying no to the makers' receiver is not saying no to the public form, which stays beside it.

**CH3. What is sent is the text on the page, and a number for it.** One request, to one fixed address of the receiver, with encryption. It holds the report as the page shows it, line for line, and a number that the browser makes for this one report from random bits, so that the report can be deleted ([CH7](#91-the-rules)). The page says before the press that a number goes with the report, and shows it afterwards. This is the one thing in which these rules differ from rule NW8 of the broken-site flow, which wants "no identifier" in such a request: the number is made anew for every report, from nothing that the browser knows, so two reports of one copy cannot be joined by it, and it is there for the person's use. The request holds nothing else that tells one copy from another: no cookie, no address of a page, no language, no name of the browser beyond the report's own line. Nothing an answer brings is kept, and no secure connection is taken up again from an earlier one, as [rule UC4 of own requests](../own-requests.md#52-the-rules) has it for its three.

**CH4. Its own piece of code, and the same road as pages.** The request is made by a small piece of code that is given the text of the page and the number, and nothing else. It is not the door of own requests: a fourth kind of request through that door would be a change to that document ([its rule UR4](../own-requests.md#4-the-rules-about-the-list)), and this document asks for none. It does not use the engine's loading of pages, which adds what a page's request needs. If the person has set a proxy for the browser, the request goes through it, and never round it ([rule UC7 of own requests](../own-requests.md#52-the-rules)). A report never rides on a check.

**CH5. The receiver uses an address to answer, and keeps none.** It sees the internet address that a request comes from, and the time, as every server does. Points 1, 4, 5 and 6 of [rule UL1 of own requests](../own-requests.md#82-the-rules) hold for it: an address is used only to send the answer and is written to no log; no address is looked up; a fault log is without addresses; nothing is joined to any other record. A fault log of the receiver holds no number of a report either. A report is stored with its number and the day it arrived, and with nothing else. Nobody else is brought in ([its rule UL4](../own-requests.md#82-the-rules)). The browser cannot enforce any of this, so it is a rule for whoever sets the receiver up, and the page may say only what has been checked on the receiver itself.

**CH6. A report is kept for 90 days.** The receiver deletes a report 90 days after it arrived, whole, with its number. What the makers have written about the fault by then, in their own words, stays; a line of a report that the makers copy into an issue is a name out of the browser's source. Ninety days is a judgement: long enough for a fault to be found and for the fix to reach a release, and half of the six months that a comment in Mozilla's bug tracker gives for its crash service ([section 5.4](#54-beside-the-other-browsers)). [Question 3](#16-for-the-owner-and-for-the-legal-counsel) asks whether it may stand.

**CH7. A report is deleted sooner at one button, by its number, and the way there can be found.** The browser keeps the number from the moment the request leaves, whether or not an answer came, until the report has been deleted or the 90 days have passed. A button beside the number sends one request that names that number and nothing else; the receiver deletes the report and answers the same whether it still had it or not, so that a number cannot be tried out. No account, no name and no reason is asked for. The button is on the page straight after the sending, and the list of numbers is reached from About in Settings as well, not only by an address that has to be typed. The numbers are the one thing about reports that the browser would keep, and they are a mark that a crash was reported, which [CR11](#41-the-rules) does not allow today; they go nowhere but in that one request. A person who has lost the number, with the profile, cannot point at their report, and nobody else can either; it is deleted at 90 days all the same. Whether more is owed to that person is [question 4](#16-for-the-owner-and-for-the-legal-counsel).

**CH8. Once, now, or not at all.** One press sends one report once. The browser never tries again by itself, never queues a report and never sends one at the next start. If no plain answer comes, the browser cannot tell whether the report arrived, and the page says exactly that; it never says that nothing was sent. A second press sends the same report under the same number, and the receiver keeps one report for one number, so that a report is not stored twice and can always be deleted.

**CH9. What does not change with a receiver.** Sections 4 and 5, but for CR11: the crash record, what a report holds and what it never holds. [CR8](#41-the-rules): nothing from a private window. [CQ2, CQ4 and CQ5](#61-the-rules): nothing in advance, nothing by accident, no answer remembered. A receiver adds a place to send to. It adds nothing to a report. Four sentences of today's pages do change, and are part of the change of CH1: the first sentence of the page, which says that nothing on it is sent anywhere; the sentence under the text field, which speaks of the public form only; "Copied. Nothing was sent.", which could not be said after a sending ([CH8](#91-the-rules)); and "It keeps no list of crashes.", on the page that is opened by its address, which would stand beside the list of numbers of CH7. And [CR11](#41-the-rules) gains its one exception, those numbers.

### 9.2 Builds, worked

What a build has to have before it goes out with the crash line, and what stops any build:

| # | A build with | Goes out? | Why not |
| --- | --- | --- | --- |
| 1 | No crash line: the browser of today | yes |  |
| 2 | The crash line; the public form; the private form; someone named who deletes posts; nothing of the engine's words on the page of a stopped tab; tests CT1 and CT2 passed; no private windows; tried on each system that it keeps no image of memory | yes |  |
| 3 | The same, and the public form does not exist | no | the crash line is shown, and a report has nowhere to go (CV2) |
| 4 | The same as row 2, and the private form does not exist | no | the page names a private form, and there is none (CV1) |
| 5 | The same as row 2, and nobody is named who deletes posts | no | the page says that the makers delete a post, and nobody is named who does (CW5) |
| 6 | The same as row 2, and the page of a stopped tab still shows the engine's words | no | the page for a stopped tab shows the engine's words, or it was not looked at (CR3) |
| 7 | The same as row 2, and tests CT1 and CT2 have not passed | no | tests CT1 and CT2 have not passed (CV1) |
| 8 | The same as row 2, and the system has been asked, and it was not tried whether that holds | no | it has not been tried on each system that the system keeps no image of memory (CR12) |
| 9 | The same as row 2, and the build has private windows | no | the build has private windows, and test CT3 has not passed (CR8) |
| 10 | The same, and test CT3 has passed | yes |  |
| 11 | The same as row 2, and a setting "Send crash reports" | no | a setting for crash reports (CQ2) |
| 12 | The same as row 2, and a tick "Do not ask me again" | no | an answer is remembered (CQ5) |
| 13 | The same as row 2, and a button that sends a report | no | a button that sends: that is a change to the document first (CH1) |
| 14 | The crash line, and nothing else of row 2 | no | the crash line is shown, and a report has nowhere to go (CV2); the page names a private form, and there is none (CV1); the page says that the makers delete a post, and nobody is named who does (CW5); the page for a stopped tab shows the engine's words, or it was not looked at (CR3); tests CT1 and CT2 have not passed (CV1); the build has private windows, and test CT3 has not passed (CR8); it has not been tried on each system that the system keeps no image of memory (CR12) |

Row 1 is the browser as it is. The model takes each thing of row 2 away by itself, in up to nine ways of lacking it (absent, and each value that is not plainly the one asked for), and fails if the build then goes out or if the reason is another than the one written in the examples. A setting, a remembered answer and a button that sends stop a build with a crash line and a build without one, each by itself and in that order after what a crash line lacks. A build without the crash line keeps nothing of a crash and asks nothing, whatever else it has, and the model fails if one does.

## 10. The facts, for the privacy notice

This is not wording. It is what the browser does if it is built to this document, as numbered facts, for the people who write the notice. It takes the place of the first row of [section 5.4 of the first-run screen](../first-run.md#54-facts-the-notice-has-to-agree-with) as far as crash reports go.

| # | Fact | Rules | Shown by |
| --- | --- | --- | --- |
| C1 | The browser sends no crash report. No build has anything that sends one, until this document is changed | CW1, CH1 | CT4, CT8 |
| C2 | After a crash the browser may keep a crash record on the computer: of a part that shows a page, in memory, until the question is answered, the tab is closed or the browser closes; of the browser itself, in one file in the profile until its crash line is shown at the next start that is use by a person, and from then in memory like the other. A start at which a step of the first-run screen is shown and not finished is no such start, so the file can lie there over several starts | CR9, CR10 | CT6 |
| C3 | A crash record holds which part of the browser stopped, how, the kind of thread, the place in the program's source and up to sixty lines of the functions that were at work, with the number of the rest. A report holds the same, and besides the version, the kind of computer and what the person writes | CR2, section 5.1 | CT1 |
| C4 | Neither holds the engine's words about the fault, an address, anything of a page, anything typed, an image of memory, the name of a thread, a folder of the computer, another program's name, an identifier, or a time | CR3 to CR7, section 5.3 | CT2 |
| C5 | A crash of a part that was showing a page of a private window leaves no crash record, and nothing is asked | CR8 | CT3 |
| C6 | After each crash that left a crash record, a line that takes no focus asks the person, in the tab or tabs of that crash or, after a crash of the browser itself, in the tab in front at the next start that is use by a person; a person who closes such a tab, or never brings it to the front, does not see the line. No answer is remembered, and there is no setting. A crash in a private window, a browser that was ended from outside, and a crash while the first-run screen, or its step 1 again, is shown leave no crash record | CQ1, CQ2, CQ4, CQ5, CR10, section 4.4 | CT6, CT8 |
| C7 | A person who wants the makers to have a report copies it and posts it in a public form. The form is on a service of a third party, needs an account there, and is readable by everyone. The makers delete a post when its writer asks. **Who does that, and how soon: to be supplied by the owner** | CW2, CW5 | CT4 |
| C8 | For a button that sends, which no build has: who receives a report, who runs the receiver's machines, in which country, and who can read a report. **To be supplied by the owner when a receiver is set up** | CH1, CH5 | the tests that come with the change of CH1 |
| C9 | The same: what is sent is the text that the page shows and a number made for that one report, in one request, after a press on a button under that text. Nothing else in the request tells one copy from another, and nothing an answer brings is kept | CH2, CH3 | the same |
| C10 | The same: the receiver sees the internet (IP) address that the request comes from, and the time, as every server does. It writes the address to no log and keeps it with no report | CH5 | the same, on the receiver itself |
| C11 | The same: a report is deleted 90 days after it arrived | CH6 | the same, on the receiver itself |
| C12 | The same: a report is deleted sooner at the press of one button, by its number. The browser keeps the number for 90 days at most. Without the number a report cannot be found. **Where a person who has lost the number can write: to be supplied by the owner** | CH7 | the same |
| C13 | At a crash that the program does not find itself, the system may keep an image of the program's memory or make a report of its own. That is not the browser's report. The browser is to ask the system to do neither, and a build has the crash line only when that has been tried and holds | CR12, section 4.5 | none yet: not observed |

C7 and C8 to C12 are the facts that nobody can supply yet. C13 is listed because a person would not think of it.

## 11. Keyboard, pointer and focus

### 11.1 The rules

**CK1. Tab moves through the page in the order of doing.** What the person was doing, the report's text, and then the buttons ([section 11.2](#112-where-tab-stops)). The report's text comes before every button, so that a person who moves by Tab passes what will be copied before they can copy it. When the page opens, focus is on its first stop; on the page that has no crash to show, which has no control, it is on the page itself.

**CK2. The crash line does not take focus, and can be reached.** F6, which moves between the toolbar and the page, stops at the crash line when one is shown, as [rule NK6 of the broken-site flow](broken-site.md#121-the-rules) has it for its line: toolbar, line, page. Where a line of that flow is shown under the crash line ([CQ8](#61-the-rules)), F6 goes: toolbar, crash line, the other line, page; and a key or a button acts on the line that has focus, and on no other. Tab reaches its buttons in the same place. Focus goes to "See the report" first, and F6 from either button goes on. The pointer presses the buttons; a click elsewhere on the line does nothing.

**CK3. Escape answers nothing.** With focus on the crash line, on either button, Escape puts focus back in the page and leaves the line as it is; F6 reaches it again. Only a press on "No" is a no: that answer is final ([CQ4](#61-the-rules)), and a key that people press to get out of a place must not give it. In this the crash line differs from the line of the broken-site flow, which Escape closes ([its rule NK5](broken-site.md#121-the-rules)): closing that line loses nothing. On the crash report page Escape does nothing.

**CK4. Enter and Space press the button that has focus, and nothing else.** In the text field and on the report's text they press nothing: no key in a field of the page copies or opens a form.

**CK5. Sizes and the ring.** Every control of these screens is at least 24 by 24 logical pixels and preferably 32, and the control that has focus has a visible ring, as [the UX direction](../ux-direction.md#8-what-the-minimal-window-of-55-should-already-respect) asks of every control.

**CK6. After a press, focus is somewhere that still exists.** After "No" the line is gone and focus is in the page of the tab, as [rule NK5 of the broken-site flow](broken-site.md#121-the-rules) has it for its line. After "See the report" it is on the first stop of the crash report page, in the new tab. After "Copy the report" it stays on that button, and the sentence that appears under it is said without moving it ([CA3](#12-what-a-screen-reader-is-given)). After either button that opens a form, the form's tab is in front; in the crash report page focus stays on the button that was pressed, and is there when the person comes back.

### 11.2 Where Tab stops

| Screen | Stops, in order |
| --- | --- |
| The crash line | "See the report", "No" |
| The crash report page | "Say what you were doing, if you like", "The report, in full", "Copy the report", "Open the public form", "Open the private form" |
| The same, after "Copy the report" | "Say what you were doing, if you like", "The report, in full", "Copy the report", "Open the public form", "Open the private form" |
| The crash report page, opened by its address | none: the page has no control, and focus is on the page itself |

### 11.3 Runs of keys, worked

| # | Screen | Keys, from where focus is when the screen appears | Focus ends on | Pressed |
| --- | --- | --- | --- | --- |
| 1 | The crash line | Enter | the page of the tab | nothing |
| 2 | The crash line | Space | the page of the tab | nothing |
| 3 | The crash line | Escape | the page of the tab | nothing |
| 4 | The crash line | Tab, Enter | the page of the tab | nothing |
| 5 | The crash line | F6 | "See the report" | nothing |
| 6 | The crash line | F6, Tab | "No" | nothing |
| 7 | The crash line | F6, Shift+Tab | "No" | nothing |
| 8 | The crash line | F6, Tab, Tab | "See the report" | nothing |
| 9 | The crash line | F6, F6 | the page of the tab | nothing |
| 10 | The crash line | F6, Tab, F6 | the page of the tab | nothing |
| 11 | The crash line | F6, F6, Enter | the page of the tab | nothing |
| 12 | The crash line | F6, Enter | the new tab: its first stop | "See the report" |
| 13 | The crash line | F6, Space | the new tab: its first stop | "See the report" |
| 14 | The crash line | F6, Tab, Enter | the page of the tab | "No" |
| 15 | The crash line | F6, Tab, Space | the page of the tab | "No" |
| 16 | The crash line | F6, Escape | the page of the tab | nothing |
| 17 | The crash line | F6, Tab, Escape | the page of the tab | nothing |
| 18 | The crash line | F6, Tab, Escape, F6 | "See the report" | nothing |
| 19 | The crash report page | none | "Say what you were doing, if you like" | nothing |
| 20 | The crash report page | Enter | "Say what you were doing, if you like" | nothing |
| 21 | The crash report page | Tab | "The report, in full" | nothing |
| 22 | The crash report page | Tab, Enter | "The report, in full" | nothing |
| 23 | The crash report page | Tab, Tab | "Copy the report" | nothing |
| 24 | The crash report page | Tab, Tab, Enter | "Copy the report" | "Copy the report" |
| 25 | The crash report page | Tab, Tab, Tab, Space | "Open the public form" | "Open the public form" |
| 26 | The crash report page | Shift+Tab | "Open the private form" | nothing |
| 27 | The crash report page | Shift+Tab, Enter | "Open the private form" | "Open the private form" |
| 28 | The crash report page | Tab, Tab, Tab, Tab, Tab | "Say what you were doing, if you like" | nothing |
| 29 | The crash report page | Tab, Tab, Escape | "Copy the report" | nothing |
| 30 | The crash report page, opened by its address | Tab, Enter, Escape | the page itself | nothing |

Each run names where it has to end, and the model fails if it ends elsewhere. Beyond the rows, the model tries Enter, Space and Escape on every stop of every screen, Tab and Shift+Tab from every stop in both orders, and F6 from each button of the line. In runs 1 to 4 focus is in the page of the tab and the keys go to that page; the model does not follow them there. The model's runs go round within a screen, and in the window they go on into the toolbar.

## 12. What a screen reader is given

**CA1. Every control has a type and a name;** the table gives them, in the terms of [the route for screen readers](../accessibility-route.md). A button's name is its words, with one exception: "No" has the name "No, close this message", built like the name that the broken-site flow gives its "Close"; what it answers is in its description (CA2).

**CA2. No sentence is in unfocusable text alone.** Text that is not a control is passed over by Tab. So each sentence of these screens is also the description of the page or of the control it stands with: the words of the crash line are the description of each of its two buttons, the two sentences above "Open the public form" are that button's description, and the sentence under a field is that field's. The model works this out from the page as it is drawn: it fails if the sentences above a button are not that button's description, if a button of the crash line lacks the line's words, or if a sentence, a heading, a button, a label or a status of [section 13](#13-every-word) is in no row of the table.

**CA3. What appears by itself is said once, and focus does not move.** The sentence of the crash line and "Copied. Nothing was sent." are given as status messages are: the W3C calls a status message a "change in content that is not a change of context", and asks that it can be "presented to the user by assistive technologies without receiving focus".[12] The crash line is more than its sentence, since it has two buttons; those are reached by F6 ([CK2](#111-the-rules)), and the spoken sentence does not say so. A person who missed the words when they were said finds them again on either button. That is as the broken-site flow has its line, and [follow-up 10](#17-proposed-follow-ups) puts it to the usability test.

**CA4. The tab's title is the page's heading,** as [rule NA5 of the broken-site flow](broken-site.md#13-what-a-screen-reader-is-given) has it. The report's text is a read-only field named "The report, in full"; its value changes as the person writes, and those changes are not spoken (its rule NA4).

| Thing | Type | Name | Description, or what is said |
| --- | --- | --- | --- |
| The crash line, when it appears | `Status` |  | "A part of this browser stopped while it was showing a page in this tab." "Do you want to see a report of the crash? Looking at it sends nothing." or "Before this start, this browser stopped by itself." "Do you want to see a report of the crash? Looking at it sends nothing." (the words of the line, whichever line it is; said once, and focus does not move) |
| "See the report" | `Button` | "See the report" | "A part of this browser stopped while it was showing a page in this tab." "Do you want to see a report of the crash? Looking at it sends nothing." or "Before this start, this browser stopped by itself." "Do you want to see a report of the crash? Looking at it sends nothing." (the words of its line, whichever line it is) |
| "No" | `Button` | "No, close this message" | "A part of this browser stopped while it was showing a page in this tab." "Do you want to see a report of the crash? Looking at it sends nothing." or "Before this start, this browser stopped by itself." "Do you want to see a report of the crash? Looking at it sends nothing." (the same words; its name is longer than its word) |
| The crash report page | `Document` | "A report of a crash" | "Nothing on this page is sent anywhere. This is what this browser kept of the crash. You can copy it and post it yourself in a public form." "The report names the part of this browser's own program that stopped. This browser puts no address into it, nothing of any page, and nothing that tells you or this computer from anyone else." |
| The text field | `TextInput` | "Say what you were doing, if you like" | "Leave out passwords, names and anything else that is private: the form is public." |
| The report's text | `MultilineTextInput` | "The report, in full" | "This is everything. Nothing is added when you copy it, and this browser keeps no copy." (read-only; its value is the report, and it changes without being said) |
| "Copy the report" | `Button` | "Copy the report" |  |
| After it is pressed | `Status` |  | "Copied. Nothing was sent." |
| "Open the public form" | `Button` | "Open the public form" | "This opens a page of code.example in a new tab, and sends it nothing of the report. To post there you need an account with it. What you post can be read by everyone, under your account's name." "A post stays in the public form until it is deleted. If you want yours deleted, say so in a comment under it, and the makers delete it." |
| "Open the private form" | `Button` | "Open the private form" | "If the crash comes back every time you open a certain page, it may be a security problem. Then do not post the report in the public form, where everyone can read it. Report it in the private form. That form is another page of code.example: it opens in a new tab, and it needs an account with it too." |
| The page, opened by its address | `Document` | "There is no crash to report here" | "After a crash, this browser asks whether you want to see a report of it. It keeps no list of crashes." |

None of these was heard.

## 13. Every word

**CV1. A sentence is shipped only while what it says is true.** That is [rule NV3 of the broken-site flow](broken-site.md#3-every-case). Here it bears on the second paragraph of the page ([CP8](#71-the-rules)), which waits for tests CT1 and CT2; on the sentence about deleting a post ([CW5](#81-the-rules)), which waits for someone who does it; and on the sentence and the button that name the private form ([CP5](#71-the-rules)), which wait for that form.

**CV2. Until a report has somewhere to go, the browser keeps nothing of a crash and asks nothing.** A build ships the crash line only when the public form exists. Before that there is no crash record, in memory or in the profile, since a record that can be shown to nobody is kept for nothing. A file that an earlier build left is deleted, unread, at the next start that is use by a person.

### 13.1 The words of this document

| Name | Words | Where | What it is |
| --- | --- | --- | --- |
| `ask_page` | A part of this browser stopped while it was showing a page in this tab. | The crash line, in each tab whose page stopped | text |
| `ask_browser` | Before this start, this browser stopped by itself. | The crash line, at a start after the browser itself stopped | text |
| `ask_look` | Do you want to see a report of the crash? Looking at it sends nothing. | The crash line, after its first sentence | text |
| `ask_see` | See the report | Button of the crash line | button |
| `ask_no` | No | Button of the crash line | button |
| `ask_no_name` | No, close this message | That button's name for assistive tools, and its tooltip | label |
| `page_title` | A report of a crash | Heading of the crash report page | heading |
| `page_intro` | Nothing on this page is sent anywhere. This is what this browser kept of the crash. You can copy it and post it yourself in a public form. | First paragraph of the crash report page | text |
| `page_holds` | The report names the part of this browser's own program that stopped. This browser puts no address into it, nothing of any page, and nothing that tells you or this computer from anyone else. | Second paragraph | text |
| `page_describe` | Say what you were doing, if you like | Label of the text field | label |
| `page_delete` | A post stays in the public form until it is deleted. If you want yours deleted, say so in a comment under it, and the makers delete it. | Above the button that opens the public form, after the sentence taken from the broken-site flow | text |
| `page_security` | If the crash comes back every time you open a certain page, it may be a security problem. Then do not post the report in the public form, where everyone can read it. Report it in the private form. That form is another page of {form_host}: it opens in a new tab, and it needs an account with it too. | Above the button that opens the private form | text |
| `page_none` | There is no crash to report here | Heading of the page when it is opened by its address | heading |
| `page_none_how` | After a crash, this browser asks whether you want to see a report of it. It keeps no list of crashes. | Under that heading | text |
| `r_kind` | A crash of the browser | A report: its first line | report |
| `r_part` | What stopped: {part} | A report | report |
| `r_how` | How it stopped: {how} | A report | report |
| `r_description` | Description: {description} | A report, if the person wrote one | report |
| `r_browser` | Browser: version {version}, {platform} | A report | report |
| `r_thread` | Thread: {thread} | A report, for a fault that the program found | report |
| `r_where` | Where: {file}, line {line} | A report, where the place is known | report |
| `r_steps` | Steps before it: {count} | A report, for a fault that the program found; the lines of the steps follow, set in, and the number is the number of those lines before any are left out | report |
| `r_more` | and {n} more that are not listed | A report, after the sixtieth line of steps | report |
| `w_part_page` | the part that shows a page | Filled into "What stopped" | word |
| `w_part_browser` | the browser itself | Filled into "What stopped" | word |
| `w_how_fault` | by itself, at a fault it found | Filled into "How it stopped" | word |
| `w_how_lost` | it was ended or lost, and no more is known | Filled into "How it stopped" | word |
| `w_outside` | (outside this browser's own code) | A step that is not in a file of the browser's package | word |
| `w_unnamed` | (a step of this browser that has no name) | A step in a file of the browser's package of which neither a name nor a place is known | word |
| `w_no_file` | (a file outside the browser's source) | A path that cannot be named | word |
| `w_at` | ({program}, at {number}) | A step in a build that holds no names | word |
| `w_t_script` | script | Kind of thread | word |
| `w_t_style` | style | Kind of thread | word |
| `w_t_worker` | worker | Kind of thread | word |
| `w_t_network` | network | Kind of thread | word |
| `w_t_storage` | storage | Kind of thread | word |
| `w_t_painting` | painting | Kind of thread | word |
| `w_t_canvas` | canvas | Kind of thread | word |
| `w_t_fonts` | fonts | Kind of thread | word |
| `w_t_media` | media | Kind of thread | word |
| `w_t_tabs` | tabs and frames | Kind of thread | word |
| `w_t_window` | the window | Kind of thread | word |
| `w_t_another` | another | Kind of thread, for every name that is not on the list | word |

Forty-three strings. A word in braces is filled in when the sentence is shown. The model fails if a string is in no table and no drawing above it; if one holds a word that these screens do not use (words of thanks, of apology or of asking a favour, "safe", "secure", "trusted" and their kin, the engine's words for a crash), a name of a product or of a company, a number, an exclamation mark, or a spelling that is not British; or if one holds a form of the word "send" anywhere but in the four places where a string says that nothing is sent. The word `preck-shell` in the examples is the name of a file of the program, which the string for a step without a name is filled with.

### 13.2 Words taken from the broken-site flow

| Its name there | Words | Where it stands here | What it is |
| --- | --- | --- | --- |
| `rep_describe_note` | Leave out passwords, names and anything else that is private: the form is public. | Under the text field | text |
| `rep_text` | The report, in full | Label of the report's text | label |
| `rep_text_note` | This is everything. Nothing is added when you copy it, and this browser keeps no copy. | Under the report's text | text |
| `rep_copy` | Copy the report | Button | button |
| `rep_copied` | Copied. Nothing was sent. | Said, and shown under the button, after it is pressed | status |
| `rep_form_note` | This opens a page of {form_host} in a new tab, and sends it nothing of the report. To post there you need an account with it. What you post can be read by everyone, under your account's name. | Above the button that opens the public form | text |
| `rep_form` | Open the public form | Button | button |
| `rep_private` | Open the private form | Button | button |

Eight strings. They are that document's words and stay its to change; the model reads the table of its section 14 and fails if one of them has other words there. It also fails if the name of that flow's button that closes is no longer "Close this message", which the name of "No" here is built like, or if one of six values is not in that document: the two addresses of the forms, their host, the version and the kind of computer of the drawings, and the limit of 1,000 characters. The model of that flow was deleted when its tables became unit tests of the window (issue #291). What it made of 22 written texts was recorded from it before, and this model fails if it makes another line of one of them. The window's own function for a written text, `tidy` in `preck/shell/src/broken/report.rs`, is not run by the model; what a person writes on the crash report page should go through that same function ([follow-up 1](#17-proposed-follow-ups)).

## 14. Tests

None of these can be run today. Until they can, the model stands in for the first. A second script in the model's folder breaks the model on purpose, one fault at a time, and says how each was noticed. [The model's README](crash-reports/model/README.md) gives the numbers of each round, and says what the examples check and what a second reader found.

**CT1. The tables of this document as unit tests.** The rows of sections 4.2, 4.3, 4.4, 5.2, 6.3, 9.2 and 11.3, against the browser's own functions: a cleaned path, the kind of a thread, whether a crash record is made, the text of a report, which tabs show a crash line, whether a build goes out. Every string of section 13.1 is in the text module under its name.

**CT2. Nothing of the page, in the real thing.** A test page with a planted word in its address, its title, its text, a field that was typed into, a cookie and the name of a worker's file is opened in a test build that can be told to stop: the part that shows the page at a fault whose words hold another planted word, and the same part ended from outside. For each, the crash record as it is held, the text of the report, the clipboard after "Copy the report" and every file of the profile are searched for the planted words, and for the name of the folder that the test build was built in. None is there.

**CT3. A private window leaves nothing.** In a build that has private windows: the same two crashes in a tab of a private window, and of a part that shows a private tab and an ordinary one. No crash line in any window, no crash record, and nothing of the crash in the profile after the browser is closed. The page of the stopped tab shows nothing of the engine's words. A build without private windows has nothing to try here, and says so in its release check.

**CT4. Nothing is sent without a click.** With the network watched from outside the program, as in test NT2 of the broken-site flow, and with a profile whose tabs show only pages of the browser's own, so that tabs that come back load nothing: bring both kinds of crash about; press "No" in one run and "See the report" in another; write, select and copy; close the page; start the browser after a crash of the browser itself. No connection is opened and no name is looked up. Then press each of the two buttons that open a form: one connection each, to the one host, for the one fixed address, with nothing of the report. And with a check switched on and its clock moved: the browser's own requests are, byte for byte, what test UT1 of own requests expects, before a crash and after one.

**CT5. What is copied is what is shown.** For both kinds of crash, with and without a description: the clipboard after "Copy the report" holds exactly the text of the report field.

**CT6. The crash line, and what is kept.** The rows of section 6.3 in the window. The crash line never has focus after it appears; F6 and Tab reach it. After "No", after closing the tab and after closing the browser, nothing of the crash is in memory that a second "See the report" could show, and no file of it is in the profile. After a crash of the browser itself there is one file, and after the next start that is use by a person there is none. Where a line of the broken-site flow is shown as well, both are there, the crash line above, and closing one leaves the other. A start with a profile whose step 1 is shown again shows no crash line until the step is finished, and the file is untouched until then; the same for the self-check. The browser is also quit at that step and started again, twice: each start shows the step and no crash line, the file is as it was, byte for byte, and the crash line comes when the step is finished (rows 18 and 23).

**CT7. Keyboard and names.** The runs of section 11.3 in the window, with where focus is after each press ([CK6](#111-the-rules)); and, with a line of the broken-site flow under the crash line, F6 from the toolbar to the crash line, to the other line and to the page. Every control of section 12 is in the accessibility tree with its type, its name and its description.

**CT8. Release checks.** The rows of section 9.2 as a check that a release has to pass: a build with the crash line has the public form and the private form, has someone named who deletes posts, has passed CT1 and CT2 (and CT3, if it has private windows), shows nothing of the engine's words on the page of a stopped tab, and has been tried on each of its systems for an image of memory; no build has a setting for crash reports, remembers an answer, or has anything that sends a crash report.

**CT9. A button that sends.** Its tests come with the change that [CH1](#91-the-rules) asks for, and are written then.

## 15. What this needs from the engine and the window

### 15.1 The engine and the window

The code was read on `dev` at commit `a98ff16975`, on 12 December 2026. It was read, not run, and only the files named were looked at, so "not found" means not found there. Between that commit and `7640fffd0e`, two of the files named here changed, `components/config/opts.rs` and `ports/servoshell/prefs.rs`, each in a comment only.

Between `7640fffd0e` and `441977c763`, which was merged into the branch on 16 December 2026, the window was given the line under the toolbar, the pages for a load that failed and the report page of the broken-site flow (issue #291), and several tabs (issue #344, [the specification of tabs](tabs.md)), among other things. Eight of the files of code named here changed: `preck/shell/src/engine.rs`, `components/config/opts.rs`, `components/constellation/constellation.rs`, `embedder.rs` and `event_loop.rs` beside it, and `components/servo/servo.rs`, `webview.rs` and `webview_delegate.rs`. Every function, value and sentence that this table names was looked for again at that commit and found, and none of the changes is inside a function that is named here. `opts.rs` gained the list of the options that a content process is given at its start (issue #94), and `hard_fail` and `multiprocess` are on that list. The window still builds the engine with `ServoBuilder::default()`; it also turns on preferences of the engine, for permissions, notifications, a person's position, the clipboard and accessibility, and none of them is about a fault. The two defaults in `opts.rs` are as they were, and so is the window's `notify_crashed`. No tab is private yet. Of the documents named here, four changed: the broken-site flow and settings each say that their model is deleted, the study of the process split marks three of its gaps as done, and the design of the Windows lockdown grew; what this document takes from each is in it as before. The report page of the broken-site flow has its two buttons that open a form, and they load the page for a new issue and the page for a private report of the repository that holds the browser's source (`FORM` and `PRIVATE_FORM` in `preck/shell/src/broken/report.rs`); whether those two pages answer was not tried. A form with fields and labels of its own, as [follow-up 3 of that flow](broken-site.md#19-proposed-follow-ups) asks for, was not found in the repository, and that form is what "the public form exists" means in [CV2](#13-every-word) and in row 3 of [section 9.2](#92-builds-worked). Where a row says more than that, it says so.

| Needed for | What was found | What is missing |
| --- | --- | --- |
| That the window is told of a stopped page at all | The window builds the engine with `ServoBuilder::default()` in `preck/shell/src/engine.rs` and sets no options. The defaults in `components/config/opts.rs` are `hard_fail: true` and `multiprocess: false`. `handle_panic` in `components/constellation/constellation.rs` begins by ending the program when `hard_fail` is set. Both tests that show the window being told turn it off first: `test_crash_in_webview` in `components/servo/tests/crash.rs`, which also sets a hook of its own so that the fault is logged, and `test_notify_crashed` in `components/servo/tests/multiprocess/notify_crashed.rs`, the test of #88, which also turns `multiprocess` on. `hard_fail` is looked at in `handle_panic` and nowhere else in that file. `handle_panic` is reached when a `LogEntry::Panic` arrives, which `log_entry` makes of an error that is logged while a thread is panicking, and from `handle_event_loop_lost`, which is for pages in processes of their own. For a page in the window's own process, `handle_send_error` calls `handle_panic_in_webview` itself, which does not look at `hard_fail`: it tells the window for the one tab whose message failed, and tells nobody when it does not know the page. The window calls `Servo::setup_logging` when it makes the engine, so what a thread logs reaches the constellation. The code of a page's own thread was not read | In the window: `hard_fail` off; pages in content processes (#88, [the study of the process split](../process-split.md)); and in every process a hook that logs the fault, as the engine's own window has. Until then, what a fault of a page does in the window is not established and has to be tried (finding 1 of section 3) |
| CR1, CR2: a crash record of a part that shows a page | `WebViewDelegate::notify_crashed` in `components/servo/webview_delegate.rs` hands the window the tab, a reason and, where there is one, a trace, each as one text. `Servo` calls it for `ConstellationToEmbedderMsg::Panic` (`components/servo/servo.rs`, `components/constellation/embedder.rs`), which `handle_panic_in_webview` in `constellation.rs` sends once for each tab of the part that stopped. The window's `notify_crashed` in `preck/shell/src/engine.rs` keeps the reason and not the trace | The trace as a list of steps, each with its function, its file and line, and the file of the program it is in, in the place of one text that the window would have to take apart. The place of the fault by itself |
| CR3: the engine's words apart from the trace | `log_entry` in `components/constellation/logging.rs` makes a `LogEntry::Panic` of the text that was logged and of a trace taken at that moment. The text is the words; the trace is the second value. The constellation also keeps the last warnings and faults, each with the name of its thread, in `handled_warnings` | Nothing for the words: the window can let the first value go. What reads `handled_warnings`, and whether it can reach a page, was not looked at |
| CR3, CQ9: nothing of the engine's words on the page of a stopped tab | `handle_panic_in_webview` gives the tab a page whose `LoadData` carries the reason and the trace, and `components/script/dom/servoparser/mod.rs` puts them into the engine's file `crash.html` (`Resource::CrashHTML`; `components/default-resources/resources/crash.html`), which shows them under "Servo crashed!" | A page that shows neither; [the broken-site flow](broken-site.md#16-what-this-needs-from-the-engine-and-the-window) asks for a page of the window's own in that place. At `441977c763` the window has the words of that page (`FAIL_CRASH_H`, `FAIL_CRASH_B` and `FAIL_CRASH_T` in `preck/shell/src/strings/broken.rs`) and shows it for nothing: it puts a page of its own in the place of an engine's page that it knows by its title, "Error loading page" or "Certificate error" (`preck/shell/src/engine.rs`), and the engine's page for a stopped tab has no title. [`docs/shell.md`](../../shell.md) lists "crash" among the kinds that wait for the engine |
| CR4: the kind of thread | The loggers send the thread's name to the constellation with the fault: `ScriptToConstellationMessage::LogEntry` from a process that shows pages, `EmbedderToConstellationMessage::LogEntry` from the first process (`logging.rs`). It is not handed on to the window. The thread of a worker is named `WW:dedicated`, with no address (issue #2009; `components/script/dom/workers/dedicatedworkerglobalscope.rs`) | The thread's name for the window, which makes a kind of it and lets the name go |
| A part that was lost, and a part that could not be started | `handle_event_loop_lost` in `constellation.rs` reports a lost part with no trace and a sentence: "The content process of this page ended unexpectedly" when its lifeline closes, and one that carries the text of an error when the process cannot be reached. Where the page runs in the window's own process, the sentence is another one with the text of an error. A process that could not be started is told to the window from another place in the same file, with such a sentence and no page for the tab. `reap` in `components/constellation/process_manager.rs` waits for the process, and `Process::wait` in `preck/process/src/process.rs` returns how it ended; `reap` does nothing with that | A mark that tells apart a fault that was found, a part that was lost and a part that could not be started, in the place of the absence of a trace and the wording of a sentence. How the process ended, if a report is ever to say more than "lost"; that would be a change to this document first |
| CR8: which kind of window a tab is in | The constellation knows whether an event loop is private (`is_private` in `components/constellation/event_loop.rs`) and keeps two sets of network and storage threads. No way for the window to open a private tab was found in `components/servo/webview.rs` or `webview_delegate.rs` | Private tabs; and with them, that the window knows for each tab of a stopped part which kind it was |
| Finding 3 of section 3 | `handle_panic_in_webview` starts the page that takes the stopped page's place with `let is_private = false;` | Corrected in [#604](https://github.com/preck-dev/project-sisu/issues/604): it now has the old page's kind (`test_crashed_page`) |
| CR1, CR9: a crash record of the browser itself | The engine's own window sets a hook (`panic_hook` in `ports/servoshell/panic_hook.rs`, set in `ports/servoshell/desktop/cli.rs`) that prints the words, the thread and the place. A search of `preck/` for `set_hook` and `panic_hook` found none outside tests | A hook in the window's first process that writes the crash record and ends the program. With `hard_fail` off, `handle_panic` returns early when the fault belongs to no page, and what the engine does after that was not established |
| The browser itself, ended by a signal | `install` in `ports/servoshell/crash_handler.rs` handles four signals on Linux and macOS: it prints a trace and raises the signal again. On other systems it is empty | Nothing is asked for: no record ([CR1](#41-the-rules)). A watcher beside the browser could make one, and is a change to this document first ([follow-up 14](#17-proposed-follow-ups)) |
| CR12: no image of memory | Not found: nothing in the files read asks the system for it | [Section 4.5](#45-what-the-system-does-by-itself), tried on each system |
| CR5, CR6: names and paths in the program | Not looked at in a build. Two faults that this repository has on record show paths of its own source written from the source: `components/servo/servo.rs` in [the design of the Windows lockdown](../process-lockdown-windows.md), and `preck\process\tests\windows_lockdown.rs` in [its results](../process-lockdown-windows/results/broken-versions.txt). How a release writes the paths of packages and of the library, and whether it holds the names of its functions, was not looked at | For the build: that the paths of the browser's own source are written from the source in every build that goes out; for the window, the list of the packages and repositories that the build is made from, and the compiler's number ([CR5](#41-the-rules)); and the list of the files of the package ([CR6](#41-the-rules)) |
| CQ1: tabs that come back | At `441977c763` the window writes down the addresses of the tabs that show a page of the web while the setting asks for the tabs from last time, and opens them at the start ([rule TB11 of tabs](tabs.md#2-what-we-do-and-why); `remember_tabs` and `restore_tabs` in `preck/shell/src/app/tabs.rs`). [Settings](settings.md#51-general) and [the first-run screen](../first-run.md#14-what-this-needs-from-the-browsers-engine-and-the-window) have the rules | That tabs come back after a crash whatever the setting says, which [rule EG2 of settings](settings.md#51-general) asks for. Until then, a start after a crash with the setting off has one tab, and the crash line is in it |
| The crash line, the page | Nothing needed from the engine: they are drawn by the window, like the new tab page. At `441977c763` the window has the line and the report page of the broken-site flow, which these two are built like (`preck/shell/src/broken/line.rs`, `preck/shell/src/report_page.rs`; issue #291), and each tab has a line of its own ([rule TB9 of tabs](tabs.md#2-what-we-do-and-why)), as [CQ1](#61-the-rules) needs | The window has neither yet |

### 15.2 Settings, and what is kept

It needs no setting, and asks that there be none ([CQ2](#61-the-rules)).

| Kept | Where | Until | Why |
| --- | --- | --- | --- |
| The crash record of a part that shows a page | In memory | The crash line is answered, its tab is closed, a newer crash takes its place there, or the browser closes or stops | CR9 |
| The crash record of the browser itself | One file in the profile | Its crash line is shown at the next start that is use by a person, which is no start at which a step of the first-run screen is still owed; from then on, as the row above | CR9, CR10 |
| The report, while its page is open | In memory | The page is closed, or the browser closes or stops | CP6 |

Nothing else. The first two hold nothing that a report does not show.

## 16. For the owner, and for the legal counsel

**No decision is needed to merge this document.** Six things are the owner's to know.

1. **A report has nowhere to go yet.** The public form of the broken-site flow does not exist ([its follow-up 3](broken-site.md#19-proposed-follow-ups)). Until it does, a build keeps nothing of a crash and asks nothing ([CV2](#13-every-word)). A build with the crash line needs the private form as well ([CV1](#13-every-word)).
2. **Reports need a reader, and posts need someone who deletes them.** [Note 1 of section 18 of the broken-site flow](broken-site.md#18-for-the-owner-and-for-the-legal-counsel) says the first of reports of sites; it holds here. The second is new: the page promises that the makers delete a post when its writer asks ([CW5](#81-the-rules)), and that needs someone with the right to delete in the repository, and a time within which it is done. Without that person a build does not get the crash line.
3. **A receiver costs what a host costs, and is not designed yet.** Section 9 has the rules for it and no screens. It would be one more reason for the host of [note 1 of section 15 of own requests](../own-requests.md#15-for-the-owner-and-for-the-lawyer), and five facts would be the owner's to give (C8 to C12 of [section 10](#10-the-facts-for-the-privacy-notice)). Question 1 below is for a qualified lawyer, and engaging one is the owner's to do.
4. **These reports are thin on purpose.** They hold no memory, no address and none of the engine's words. A fault that shows only with one page, or only with certain values, will be hard to find from such a report. If the makers find the reports too thin, the next step is a change to this document, with the person told what is added, and not a quiet addition.
5. **What a fault in one page does to the browser today was not established** ([finding 1 of section 3](#3-a-crash-today-and-what-a-crash-report-adds)). The code that was read shows two ways: the whole program ends, or the tab is given the engine's own page, which shows the engine's words (finding 2). A third, in which nothing is told, is not ruled out. The system may keep an image of memory at a crash (finding 4). None is a decision for the owner. They are named here because they are what the test downloads may do now, and somebody should try.
6. **Three judgements the owner may want otherwise:** that there is no way to silence the question ([CQ5](#61-the-rules)); that a private window leaves no crash record at all ([CR8](#41-the-rules)); and the 90 days ([CH6](#91-the-rules)).

**Questions for the legal counsel.** They are questions. This document does not answer them, and gives no reasons of law. They are the author's guesses at what has to be settled, and there may be others. The counsel was not asked while this was written.

| # | Question | Waits for it |
| --- | --- | --- |
| 1 | Is a press on a button that sends, after the report and a text about the receiver have been shown on the page, enough of an asking for that one report? What does that text have to say, and which of facts C8 to C12 may be left to the privacy notice? | CH1, CH2 |
| 2 | The browser writes a crash record to the profile when it stops, reads it at a later start and shows it, whether or not anything is ever sent. Does that have to be said in the privacy notice, or asked about? | CR9; facts C2 and C3 |
| 3 | May a report be kept for 90 days? Does it have to be less, and is there anything of a report that has to be kept longer? | CH6; fact C11 |
| 4 | Is a button that deletes by a number enough as the way to have a report deleted? What is owed to a person who has lost the number and asks all the same? | CH7; fact C12 |
| 5 | The person posts the report themselves, on a service of a third party, under their own account. Does the page have to say more than it does before the button, and what does the form itself have to say? Are the answers those of questions 1 and 2 of [section 18 of the broken-site flow](broken-site.md#18-for-the-owner-and-for-the-legal-counsel)? | CW5; the public form |
| 6 | The makers delete a post when its writer asks. Within what time, and what has to be said about what the service itself keeps afterwards? | CW5; fact C7 |
| 7 | If a hosting company runs the receiver: what has to be agreed with it, and what does the text of the page say about it? | CH5; fact C8 |
| 8 | The first-run screen asks no age (question 6 of [its section 16](../first-run.md#16-for-the-owner-and-for-the-lawyer)). Does that answer hold for the yes to a crash report? | CH2 |
| 9 | The system may keep an image of the program's memory at a crash, or make a report of its own (fact C13). Does the privacy notice have to say so, and does it matter whether the browser has asked the system not to? | CR12 |

## 17. Proposed follow-ups

None has been filed.

1. **The window, first step:** the crash record of a part that shows a page, the crash line and the crash report page. It needs what row 2 of [section 9.2](#92-builds-worked) lists: the public form, the private form and someone who deletes posts (notes 1 and 2 of section 16), tests CT1 and CT2 passed, the system tried ([CR12](#41-the-rules)), and nothing of the engine's words on the page of a stopped tab. From the engine it needs the first six rows of section 15.1: without the fifth there is no line "Thread:", and without the mark of the sixth a tab whose part could not be started is asked about, against row 6 of [section 4.4](#44-crashes-worked). The window has several tabs since issue #344, so "See the report" can open the page in a new tab ([CP1](#71-the-rules)). The report page of the broken-site flow does not yet open its forms in one: it opens a form in the place of the report, and [`docs/shell.md`](../../shell.md) lists that among what is not there. The crash report page is specified with forms that open in a new tab, so that the report stays; opening a form in its place would be a change to this document first. What a person writes on the page goes through the window's `tidy` (`preck/shell/src/broken/report.rs`), the function that the unit tests of that flow hold.
2. **The engine and the window:** the gaps of section 15.1. First: to try what a fault of one page does in the window, and to see to it that it does not end the program (finding 1). Then: nothing of the engine's words on the page of a stopped tab; the trace as a list of steps, the place, and the thread's name for the window; a mark that tells a fault from a lost part and from a part that could not be started; a hook in the first process that writes the crash record and ends the program; and what each system has to be asked so that it keeps no image of memory ([section 4.5](#45-what-the-system-does-by-itself)), tried on Windows and Linux and looked at for macOS.
3. **The build:** whether a release holds the names of its functions; that the paths of the browser's own source are written from the source in every build that goes out, and how the paths of packages and of the library are written, since a path of another shape is not named ([CR5](#41-the-rules)); the lists that CR5 reads, of the packages and repositories that the build is made from, and its compiler; and the list of the files of the package, which [CR6](#41-the-rules) reads.
4. **For the broken-site flow (#77):** a crash line and one of its lines are both shown, the crash line above, and F6 stops at the crash line first ([CQ8](#61-the-rules), [CK2](#111-the-rules)); its rules NM3, NM4 and NK6 could say so. Escape closes its line and does not answer the crash line ([CK3](#111-the-rules)). Its public form ([its follow-up 3](broken-site.md#19-proposed-follow-ups)) gets a third label, for crash reports, and the sentence about deleting a post. Its report about the browser, with the choice "The browser closed by itself or stopped responding", stays the way to tell the makers of a crash that left no crash record. Question 5 of its section 18 can point here, and its rule NW8 could allow a number by which a report is deleted ([CH3](#91-the-rules)). Its page "This page stopped working" says "If it happens again on this page, report the site.", and the crash report page says of a crash that comes back with a certain page that it may be a security problem and belongs in the private form ([CP5](#71-the-rules)); the two stand on one screen and should not point opposite ways, so that page's advice could name the private form as well. Its rule NR12 says that a crash report "is asked about after a crash, each time"; nearer would be the words of follow-up 7. Its limit on what a person writes counts characters as the standard for text counts them, as this one does, so a letter with a separate accent can be cut at the limit ([section 18](#18-assumptions-and-limits)).
5. **For the specification of settings (#79):** the row "A switch for crash reports" of its section 5.8 is answered: none. Its sentence of section 6.5 speaks of a report that is sent; today none is. Plainer words would be "This browser sends no crash report. After a crash it may ask whether you want to see one; there is no setting for it." Its file for every account gets no entry. The crash report page is not among the tabs that come back ([CP6](#71-the-rules)), which its rule EG2 could say.
6. **For the specification of own requests (#176):** its follow-up 11 is answered ([CW4](#81-the-rules), [CH4](#91-the-rules)). The row "A crash report" of its section 3.3 can say that the browser sends none, and that a build which did would send it by a piece of code of its own after a yes on the page, and would have a second request that has a report deleted ([CH7](#91-the-rules)).
7. **For the first-run screen's specification (#129):** the first row of its section 5.4 can point here. The row "Crash reports" of its section 7.2 says "asked about after a crash, each time"; nearer would be "asked about after a crash that left a crash record; nothing is sent" ([section 4.4](#44-crashes-worked)).
8. **For the UX direction:** the row "The browser crashed" of the table in its section 5.12 speaks of the next start. A part that shows a page can stop while the browser goes on, and is asked about at once ([CQ1](#61-the-rules)); after a crash of the browser itself the question comes at the next start that is use by a person, which need not be the next start ([CR10](#41-the-rules)); and the question is whether to see a report, not whether to send one ([CQ3](#61-the-rules)).
9. **For the privacy notice (#172):** the facts of section 10.
10. **For #81, the usability test:** whether people understand that looking at a report sends nothing; whether a line after every crash is passed over or felt as nagging ([CQ5](#61-the-rules)); whether "No" is found and understood as final; whether the lines of a report mean anything to them, and whether they believe the page's second paragraph; whether they see the difference between this page and the report of a site; whether a person who uses a screen reader finds the buttons of the crash line, which its spoken sentence does not name ([CA3](#12-what-a-screen-reader-is-given)); whether the crash line, which stays until it is answered, takes too much of a small window, the more so with a second line under it ([CQ8](#61-the-rules)); whether people lose a report by closing its tab ([CP6](#71-the-rules)); and what happens to the question about the browser's own crash when a person closes the one tab that shows it, as people do with tabs that came back ([section 18](#18-assumptions-and-limits)).
11. **The public form:** see follow-up 4. Its words wait for question 5.
12. **The receiver and the button that sends:** the change of [CH1](#91-the-rules), when the owner wants it: the screens, the words, the request, their model and a second reader for it.
13. **For the legal counsel:** the nine questions of section 16.
14. **A watcher beside the browser,** for a crash that the program does not find itself. It would be a program that looks at the stopped one, so it would come here first, with what it may read.
15. **For the headless program's page** ([docs/headless.md](../../headless.md)): that it makes no crash record and asks nothing ([CR10](#41-the-rules)).
16. **Delete the model** in `docs/design/ux/crash-reports/model/` when the unit tests of CT1 exist.
17. **For the specification of tabs (#344),** which was merged while this document was in review. Its rule TB4 puts a new tab after the last, and the window opens every tab so; [CP1](#71-the-rules) asks for the crash report page in a tab beside the one it came from, which that document has no rule for: one of the two has to say where a tab goes that is opened from another. Its rule TB8 keeps no page of the window's own among the closed tabs and names the report and the welcome page, while the window keeps the page of settings: the crash report page has to be named as left out ([CP6](#71-the-rules)). And its rule TB9 speaks of the line under the toolbar of a tab, where a tab can have two, the crash line above a line of the broken-site flow ([CQ8](#61-the-rules)).

## 18. Assumptions and limits

- **Nothing here has been built, and nobody has used it.** There is no crash line, no crash report page, no public form and no receiver. The tables of sections 4.2, 4.3, 4.4, 5.1, 5.3, 6.3, 8.2, 9.2, 11.2, 11.3, 12, 13.1 and 13.2, the table of steps and the three reports of section 5.2, and the drawings come from a model in another language than the browser's.
- **This document is not legal advice, and contains no legal text.** The questions of section 16 are the author's guesses at what the legal counsel will want to settle, and the counsel was not asked while this was written.
- **The engine's code was read, not run** (sections 3 and 15), at one commit, and the items that section 15.1 names were looked for again at two later ones. What this browser's window does at a fault of a page could not be concluded from the code that was read: the code of a page's own thread is not among it, and nobody made a page stop and looked. That no message of the engine names an address was concluded from a search of a few folders that found none; a search that finds nothing does not prove that nothing is there, and CR3 does not rest on it.
- **What a system does at a crash was not observed** (section 4.5). It is taken from Microsoft's documentation and from a manual page of Linux, read on 12 December 2026. macOS was not looked at.
- **No browser was run for this document.** What others do is taken from their makers' pages, read on 12 December 2026, and from [the record of 10 December 2026](observations.md) where the text says "(seen)". A statement about another browser is a statement about that day.
- **The sources are of different ages.** Mozilla's help page on its crash reporter gives December 2023 as the day it was last updated, and the W3C's guidelines are the Recommendation of December 2024; both dates are on the pages and not among the quotations.[1][12] Mozilla's page on understanding crash reports says of itself that "This page is an import from MDN and the contents might be outdated".[3] The sentence on how long its crash service keeps reports is one comment in a bug report, which the page shows as eleven years old; it speaks of keeping crashes "available", and may not be the service's rule today.[6] The other pages bear no date that was relied on.
- **Some quotations under "Sources" are parts of sentences:** the two of the W3C, of which the first is the beginning of a longer definition;[12] the words of the manual page on what a core file is, and its sentence on the limit, which goes on;[9] Mozilla's on what its reporter collects[2] and on the files loaded into the program.[3]
- **Brave's two sentences about automatic reports** are about its test versions, as the quotation under source 5 shows, and are not used here for its release version.
- **Thin reports.** Without memory, without the engine's words and without an address, a crash report says where the program stopped and not why. For a part that was lost it says nothing but "lost". That is the price of section 5.3, and [note 4 of section 16](#16-for-the-owner-and-for-the-legal-counsel) puts it to the owner.
- **A copy that someone built themselves is not like every other.** Its numbers for steps without names, and the lines of source that it names, are those of that one build, so a report from it can be told from the reports of the makers' builds. What follows a place that the build knows is kept as it is ([CR5](#41-the-rules)): a folder that such a person added under the source, or inside a package, would be named. The page's second paragraph is true of a build of the makers'.
- **CR5 trusts three shapes.** A file is named from a package when its path has the build tool's layout and the package is on the build's list; whatever stands in that folder is taken for the package's. The same holds for a repository and for the library. A person who keeps files of their own in a folder of exactly such a name, on the computer that a copy is built on, would see them named.
- **Whether a build writes its paths as CR5 expects was not looked at.** Two faults on record in this repository show paths of its own source written from the source ([section 15.1](#151-the-engine-and-the-window)); that is two faults, on two systems. If a release writes them otherwise, its reports name no place of the browser's own source until the build is changed.
- **A function's name is taken for a name out of the program.** The model keeps a name that is one line of visible characters of plain ASCII, has no slash in it and is not shaped like a fixed line of a report. If the engine ever handed over, as a name, something made while the program ran that passes all that, it would be shown. Test CT2 would not notice that unless the planted word got there.
- **A person can write anything into the description,** an address included. The sentence under the field says what to leave out, and the report shows the line before it is copied. Nothing else guards it.
- **The limit of 1,000 characters counts characters as the standard for text counts them.** A letter with a separate accent, or a picture made of several characters, can be cut at the limit, and what is left can end in a character that is not seen. The broken-site flow cuts in the same way, and the two were kept alike ([follow-up 4](#17-proposed-follow-ups)).
- **Kinds of thread are told by the engine's names** (section 4.3), some of them guessed from their first fifteen characters. When the engine renames a thread, its kind becomes "another" until the list follows; nothing worse.
- **A crash record of the browser itself needs the profile to be writable at the worst moment.** If it cannot be written, there is none, and no question.
- **The file in the profile can be read by whoever can read the profile,** between a crash and the start that asks. It holds what a report holds.
- **The question about the browser's own crash is in one tab.** It is shown in one tab, the one in front after the start ([CQ1](#61-the-rules)), and it ends when that tab is closed, as any crash line does ([CR9](#41-the-rules)). A person who closes the tabs that came back loses the question without having read it. A crash of a page in that tab takes its place as well ([CQ6](#61-the-rules)). Making the line the window's, and not a tab's, would cure both and is not done here, so that there is one kind of crash line; [follow-up 10](#17-proposed-follow-ups) puts it to the usability test.
- **A report is lost with its page.** "See the report" ends the crash record, and the page holds the only copy; a tab closed by a slip cannot be opened again ([CP6](#71-the-rules)). Letting the command that opens a closed tab again bring the page back, while the browser runs, would cure it and would mean keeping a copy that the page says is not kept. It is left for the usability test ([follow-up 10](#17-proposed-follow-ups)).
- **Two lines at once are not drawn and not worked.** The model shows one crash line in a tab; the state with a line of the broken-site flow under it ([CQ8](#61-the-rules)) has a rule, a test and no run of keys.
- **The page of the stopped tab and the crash report page give opposite advice** for a crash that comes back with a certain page ([CQ9](#61-the-rules)); [follow-up 4](#17-proposed-follow-ups) proposes the cure, which is the broken-site flow's to make.
- **A part that shows no page and is not the browser itself,** such as the process of a shared worker, leaves no crash record ([CR1](#41-the-rules)). The pages that used it may go wrong without a word.
- **A part that could not be started cannot be told from one that was lost today,** but by the engine's words, which the window does not keep ([section 15.1](#151-the-engine-and-the-window)). Until the engine marks it, such a tab would be asked about as if a part had stopped, and its report would say "lost".
- **Section 9 is rules without screens.** They were written with screens in an earlier draft, and what they say was tried in a model that is no longer in the repository; nothing shows that they are complete.
- **Judgements, not findings:** that the browser ends after a fault in its first process (CR1); that the engine's words are left out altogether, and not offered behind a tick (CR3); the twelve kinds of thread (CR4); the folders of the source, the three kinds of place, that nothing is cut off the front of a path to the browser's own source, 200 characters, and that a path with a space or with a character outside plain ASCII is not named (CR5); sixty lines, 300 characters, that steps outside the package are not named at all, and that a name with a slash in it, or shaped like a fixed line of a report, is not used (CR6); that a private window leaves no record at all (CR8); that the file is deleted at the start that shows its line, and that there is one at most (CR9); that the line after a start is in the tab in front (CQ1); that the crash line is one line with two buttons (CQ3); that nothing silences the question (CQ5); that a newer crash takes an older one's place in a tab (CQ6); that the line stays through "Try again" (CQ7) and stands above a line of the broken-site flow (CQ8); that the page has no tick and no field for an address (CP4); the sign that the page gives for a security problem (CP5); that the two forms are the broken-site flow's and no third (CW2); that a button that sends waits for a change to this document (CH1), and each of CH2 to CH9; where focus goes after a press (CK6); that Escape on the line answers nothing (CK3); that a build without the public form keeps nothing (CV2); and every word of section 13.1.
- **The model's checks have limits of their own,** which its README lists.
- **The sentences in quotation marks in section 12** are what a screen reader is expected to be given. None was heard.
- **The made-up values** are the names that end in `.example`, the host `code.example` and its two addresses, version 1.4.2, the kind of computer, the paths with their folders and the name `ana`, the functions, and the names `preck-shell` and `preck-content` for the files of the package.

## Sources

Each was fetched on 12 December 2026. Under each source stand the sentences this document relies on, copied from the page and compared with the page's text by a program. That check shows the sentence was on the page. Whether it supports what is said here is the author's reading. Mozilla's help page[1] was read through an extractor that leaves parts of a page out; every sentence quoted from it is in the part that was read.

<!-- sources: generated from the ledger -->

- [1] https://support.mozilla.org/en-US/kb/mozillacrashreporter — Mozilla Support: Mozilla Crash Reporter
  - "Details…: Will open the Report Contents window, where you can view the technical details of the crash."
  - "The comments you post may be read by anyone."
  - "Include the address of the page I was on: When checked, the information you send to Mozilla will include the web page you visited before the crash."
  - "The submitted folder contains text files for each crash report submitted, with each file containing a crash report ID."
- [2] https://raw.githubusercontent.com/mozilla-services/socorro/main/docs/overview.rst — Mozilla: Socorro, the overview of its crash ingestion
  - "collects information about the crash (stack, register contents, bits of heap) and generates a minidump"
  - "Sending crash reports is off by default."
- [3] https://firefox-source-docs.mozilla.org/contributing/debugging/understanding_crash_reports.html — Firefox Source Docs: Understanding Crash Reports
  - "There are no fields that uniquely identify the user that a crash report came from, but if you want to know if multiple crashes come from a single user the “Install Time” field is a good choice."
  - "Some fields, such as “URL” and “Email Address”, are privacy-sensitive and are only visible to users with minidump access."
  - "DLLs loaded by antivirus software or malware often cause Firefox to crash"
  - "This page is an import from MDN and the contents might be outdated"
- [4] https://support.google.com/chrome/answer/96817?hl=en-GB — Google Chrome Help: Start or stop automatically reporting errors and crashes
  - "Memory related to the crash, which may include page contents, payment information and passwords"
  - "Extensions that you have installed"
  - "The web page that you were visiting at the time of the crash"
- [5] https://brave.com/privacy/browser — Brave: Browser Privacy Policy
  - "We use a service called Backtrace.io to store the reports. You can choose whether to send us these reports."
  - "These test versions of the Browser may automatically send crash reports to Brave so that we can identify and fix problems. A crash report can contain personal information."
- [6] https://bugzilla.mozilla.org/show_bug.cgi?id=1127741 — Mozilla Bugzilla: bug 1127741, Keeping old Crash stats
  - "We have a data retention policy for Socorro. For both privacy reasons and data storage reasons, we do not keep crashes available for more than 6 months."
- [7] https://learn.microsoft.com/en-us/windows/win32/wer/using-wer — Microsoft Learn: Using WER
  - "Beginning with Windows Vista, Windows provides crash, non-response, and kernel fault error reporting by default without requiring changes to your application. The report will include minidump and heap dump information if required."
  - "WER sends the report to Microsoft (Watson Server) if the user consented."
  - "To exclude your application from Windows error reporting, use the WerAddExcludedApplication function."
- [8] https://learn.microsoft.com/en-us/windows/win32/api/werapi/nf-werapi-weraddexcludedapplication — Microsoft Learn: WerAddExcludedApplication function
  - "Adds the specified application to the list of applications that are to be excluded from Windows Error Reporting (WER)."
- [9] https://man7.org/linux/man-pages/man5/core.5.html — Linux manual pages: core(5)
  - "a file containing an image of the process's memory at the time of termination"
  - "A process can set its soft RLIMIT_CORE resource limit to place an upper limit on the size of the core dump file"
  - "The RLIMIT_CORE limit is not enforced for core dumps that are piped to a program via this mechanism."
- [10] https://docs.github.com/en/issues/tracking-your-work-with-issues/administering-issues/deleting-an-issue — GitHub Docs: Deleting an issue
  - "People with admin permissions in a repository can permanently delete an issue from a repository."
- [11] https://docs.github.com/en/communities/moderating-comments-and-conversations/tracking-changes-in-a-comment — GitHub Docs: Tracking changes in a comment
  - "Comment authors and anyone with write access to a repository can delete sensitive information from a comment's edit history."
- [12] https://www.w3.org/TR/WCAG22 — W3C: Web Content Accessibility Guidelines (WCAG) 2.2
  - "change in content that is not a change of context"
  - "presented to the user by assistive technologies without receiving focus"
- [13] https://doc.rust-lang.org/std/result/enum.Result.html — The Rust Standard Library: Result
  - "Panics if the value is an Err, with a panic message provided by the Err’s value."
- [14] https://firefox-source-docs.mozilla.org/mobile/android/fenix/crash-reporting.html — Mozilla: Firefox for Android, crash reporting
  - "The first line of every stack trace in every crash report contains a reason - why did this crash happen."
  - "Java, the Android framework, and Mozilla are diligent about making sure that no personally identifiable information is put in any of these messages."
  - "Crash reports are never automatically sent."

<!-- sources: end -->
