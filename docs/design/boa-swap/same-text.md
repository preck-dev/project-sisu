<!-- Copyright (c) Preck.Dev

     This Source Code Form is subject to the terms of the Mozilla Public
     License, v. 2.0. If a copy of the MPL was not distributed with this
     file, You can obtain one at https://mozilla.org/MPL/2.0/. -->

# Boa: the code of a function is copied for another with the same text

- **Issue:** [#2140](https://github.com/preck-dev/project-sisu/issues/2140); the step after [#2249](https://github.com/preck-dev/project-sisu/issues/2249).
- **State, 29 December 2026:** built and measured in our fork ([pull request 207](https://github.com/Preckster/boa/pull/207)), in the browser since the pin to `7d0bee8d` (30 December).

**In short.**

- **Position 78 needs 17 % fewer instructions** (48.0 to 39.9 billion in the page's thread) and 7.8 to 6.6 s of script time. Expected were 10 %.
- **28, 94, 99, 14 and 26 need as many instructions as before.** Their times show no loss, but at 99 and 14 a small one could not be seen. Counted at 14 and 26: few functions take a copy there, and those are very short.
- **Four of five first calls at 78 take a copy** instead of being parsed, analysed, optimised and compiled.

## Where the time went at position 78

One replay each of the same recording, with a build that has a clock around each step. "Before" is the same build with the copying switched off. Milliseconds in all script threads:

| Step | Before | With copies |
| --- | ---: | ---: |
| The quick check of whole scripts | 291 | 288 |
| The parse of whole scripts, without the functions that wait | 627 | 639 |
| **Functions at their first call, all** | **2,246** | **839** |
| of it the parser | 986 | 308 |
| of it the scopes | 306 | 65 |
| of it the optimiser | 82 | 20 |
| of it compiling | 655 | 176 |
| of it copying finished code | | 191 |
| **Reading, all** | **3,164** | **1,766** |

- **"Checked, then parsed" is not the large double work.** The check of all scripts is 0.29 s. The large one is that the same functions were read again and again: 53,000 of the 61,500 functions that are called for the first time have a text that the thread has compiled before, in another frame or in another script.
- `read-before` kept the syntax trees of functions, but only for the same script, and the scopes and the compiler still ran each time.

## The change

The finished code of a function is kept by its text (the fork's topic `same-text`). When a function with the same text is called for the first time somewhere else, it gets a copy. In the copy the places in the source, the numbers of the functions inside and the scopes are put right, and the inline caches are empty. So each function still has code of its own, in its own realm.

- **When a copy is taken:** both functions are read in the same way (strict, module, kind of function), and the compiler knows the same of every name from outside: whether it exists, is a constant, and which number a constant has.
- **Compiled again, never copied:** functions in a `with`, in the text of an `eval` or around a direct `eval`, and functions with a tagged template.
- **Who shares it, and the bound:** [the next section](#who-shares-what-is-kept) (issue [#2381](https://github.com/preck-dev/project-sisu/issues/2381)).
- **The kept syntax trees are gone.** With the copies they were still found 68, 2 and 17 times at positions 78, 26 and 14.

The section "A script that is read again" of [boa-speed.md](../boa-speed.md) had decided against this for syntax trees: a walk over every kind of node, for at most 0.6 s. Finished code is easier to move, because only a few of its fields hold a place, and the copy saves the scopes, the optimiser and the compiler as well as the parser.

## Who shares what is kept

A script can find out by time whether the engine has read a text before. So since issue #2381 what is kept of scripts and functions is divided:

- **Two documents share only if both sites are the same: the top-level site and the document's own.** A site has a scheme. A frame of `ads.example` in a page of `a.example` learns nothing of the same frame in a page of `b.example`, although both can run in one thread while the first page is in the history.
- **The sites are those that the document was made with:** its own final origin and the last of its ancestors' origins. The tab is not asked, because it may show another page by then, and no address is, because that of `about:srcdoc` does not say whose it is.
- **An opaque or unknown origin shares with nobody:** sandboxed frames, `data:` pages, and a frame whose container hides its origin (`referrerpolicy="no-referrer"`).
- **Workers and worklets share with nobody.** Private windows and other processes have threads of their own, and nothing of this leaves its thread.
- **The function's own document counts,** not that of the caller who calls it first.
- **At most 32 MiB for each process,** in bytes: code, scopes, tables and texts. One context keeps no more than it leaves free, so one alone gets 16 MiB and the next one always finds room. Over that, what was not used for the longest time goes, one entry at a time. A new entry takes the place of an old one only if the old one was not used since the new one was wanted the time before.
- **The page in front may keep more:** [the section after this one](#more-room-for-the-page-in-front).
- **The first reading copies nothing.** It leaves a note, counted as 128 bytes, by which the second one finds the code in the page that has it. That goes for functions and for the top level of whole scripts and modules, which are then neither parsed nor compiled.
- **When a page leaves for good,** its scripts and functions are kept while there is room for them and their texts, those first that it needed first (`Context::keep_code_of`, called by `ScriptThread::handle_exit_pipeline_msg`). Not if no later page can have its number: a page of an opaque origin, or one that was open when the browsing data was cleared. They go before anything that was read twice.
- **A text counts from when no page holds it any more:** until then the page has it anyway.
- **"Clear browsing data" with the cache drops all of it,** by one message without content to each process that runs scripts. From then on none of it is used. A worker that is idle gives the memory back when it next runs.

What stays visible: a page can see by time that its own entries were dropped, and so roughly how much others have loaded, but not what.

The code is in `components/script/boa/runtime/kept_scripts.rs` and in the fork's `read_before.rs`; the tests are `components/servo/tests/multiprocess/read_scripts.rs`.

## More room for the page in front

Some pages have more scripts than fit into the 16 MiB of one thread, and then nothing of them is found again. So one script thread in the whole browser has room beside the 32 MiB (issue [#2478](https://github.com/preck-dev/project-sisu/issues/2478)): `js_kept_scripts_front_mib`.

- **Who has it:** the thread of the top-level page of the tab in front. With several windows that is the tab that has the focus or had it last. The address line or another program may have the focus meanwhile; that moves nothing. A tab that is shown in a window without the focus takes nothing from it. If the tab in front is hidden or closed, nobody has the room until a tab gets the focus or is shown anew; that one takes its place, with or without the focus. So a new tab has the room at once in the window that was in use, also while the keyboard is still in the address line. A tab of another window that was shown all the time does not get the room by that, only with the focus. Our window gives a page the focus only when the page has the keyboard too. After Enter in the address line the page has it (issue [#2607](https://github.com/preck-dev/project-sisu/issues/2607)), so a page whose address was typed has the room when it arrives, also if a page in another window had it. Until then that one keeps it. It is similar when the window in front is minimised or closed: the page of another window gets the room once it has the keyboard. Workers never have it, nor do frames that have a thread of their own.
- **A private window takes no part in it** (issue [#2641](https://github.com/preck-dev/project-sisu/issues/2641)). Its tabs never have the room, so a page there has to read more of its scripts again. For the others it is as if another program were in front: when a private tab is opened, shown, hidden, closed or gets the focus, the room stays where it is.
- **What it changes for the others:** nothing. The thread counts among the 32 MiB with its share, like any other, and the room comes on top: only what has no place in the share fills it. If the others come to need more, some of the share moves into the room, and it never moves back by itself. All threads together stay within the 32 MiB beside the room.
- **When the room is taken back,** what filled it is dropped first and the room goes after that, so none of it ever counts among the 32 MiB, and no other thread has to drop anything. The share stays, as for any tab in the back, but for the rest of the last entry that goes. If the others came to need more since the tab last looked, the share goes down to its bound of that moment, as it would at its next look. A page that keeps little loses nothing. The texts that an open page holds count when it leaves, as before.
- **It is taken back with all that filled it:**
  - at once when another tab is in front, or the tab is hidden;
  - after five minutes in which the thread read no script and called no function for the first time (`js_kept_scripts_idle_seconds`). The thread sees that when the browser looks the next time, so up to 30 seconds later. Its next page has the room again;
  - when less than a tenth of the system's memory is available (`js_kept_scripts_short_memory_percent`). It comes back when a fifth is. The browser asks every 30 seconds (`js_kept_scripts_look_seconds`), and only while a page could have the room.
- **Where the system cannot be asked, there is no such room.** That is so on macOS today.
- **Who shares with whom is the same as before.** The room has no say in it.
- **The size is 96 MiB,** chosen at position 78 among 32, 64, 96 and 128: the smallest with which the second visit took fewer cycles beyond the spread of five rounds. What the two visits keep there is 86 MiB, so it all fits. 64 is too little: the parts that are dropped are read again. At 57, 14 and 26 no change of the second visit's cycles was shown, in wide ranges (at 14 ± 20 %). It costs memory: at 26 the peak of the second visit rises by 3.9 % (± 1.1) and the private memory at rest by 30 MiB (± 8). At 14, where 94 MiB are kept, the range is too wide to say anything: 63 MiB (± 102).
- **On a computer with less than 8 GiB of memory it is half,** 48 MiB. The bound in the code is 7 GiB, because a computer that is sold with 8 tells a little less. What half the room gains or costs was not measured.

The constellation decides (`components/constellation/room_for_scripts.rs`) and tells the thread with `ScriptThreadMessage::SetRoomForReadScripts`. No message goes the other way, so a content process cannot ask for the room. The tests are `components/servo/tests/multiprocess/read_scripts_front.rs`.

### What a page can learn by time from it

A page that keeps more than 16 MiB of its own scripts, is left and comes again can see by time whether they are still there. It could see before that they were dropped. New are the reasons for it:

- **Its tab was hidden, or nobody used it for five minutes.** A page knows both already, from `visibilitychange` and a clock.
- **Its tab was shown, but a tab in another window got the focus.** `visibilitychange` does not tell that. `blur` and `document.hasFocus()` tell the page that it lost the focus, but not to whom. So this is new: the page can tell that the focus went to a page in another window of this browser that is not private, and not to the address line, a private window or another program. It does not learn which page or site that is.
- **Its tab was shown without the focus, and it got the room or not.** This is new too: at the moment when its tab is shown, the page can tell whether the tab in front, of any window of this browser that is not private, is shown or not. It learns nothing about that tab later, as long as it stays shown itself without the focus: it does not get the room when that tab is hidden or closed.
- **Memory was short.** This is new: one bit about the computer, for each time that the page is left and comes again, and not more often than every 30 seconds. It does not say which program or tab uses the memory.
- **About how much memory is available.** A page that takes more and more memory itself can see at which amount its scripts are gone. It learns that amount only roughly, since the browser looks every 30 seconds and other programs change it too, and only by using up nine tenths of the memory.
- **A sign from one tab to another:** a page in the back that takes and frees that much memory can give the page in front one bit in each such step. Pages of two sites that work together have easier ways while both are open.

Not visible beyond what is said above: that another tab got or lost the room, but for the rest of one entry, and for a share that is over its bound since the others came to need more: they then get what is over at this moment instead of at the tab's next look. When a page leaves, the others in its process can have less room, as before. Not visible either: what other sites have loaded. A page of another site in the same thread can push out entries as before, and with more room it does so later.

## Memory

The figures here are of the bound before issue #2381, which counted code units: at most twice 2 Mi of functions and twice 16 Mi of their sources, for each thread.

At first only the length of the functions was counted, so many long scripts with one small function each were all kept. The review found it. Resident memory in MiB of one context that reads unlike scripts of 1 Mi code units, each with one short function that is called:

| Scripts read | Before | Without this bound | With it |
| ---: | ---: | ---: | ---: |
| 200 | 416 | 418 | 416 |
| 400 | 422 | 818 | 460 |
| 600 | 422 | 1,218 | 470 |
| 1,000 | 422 | 2,018 | 377 |

- "Without this bound" are the reviewer's figures for the state before; the other two columns are from one run each of the same probe.
- **Texts given to `Function` have the bound too:** 1,000 of them leave 3,270 MiB against 3,114 before the change. The difference is about 170 MiB from the 200th text on and does not grow. The rest is the probe's own.
- **The bound costs nothing at 78:** one replay each gave 40.9 billion instructions with it and 41.5 without (the two builds also differ by fork pull requests 205, 206, 208 and 209).

## How often it is used

| Position | First calls | Copied | Milliseconds of copying |
| ---: | ---: | ---: | ---: |
| 78 | 61,500 | 50,343 | 191 |
| 14 | 19,382 | 3,155 | 6 |
| 26 | 14,500 | 1,415 | 2 |

One run each. At 14 and 26 the copied functions are very short, so nothing is saved there that shows.

## Replays

servoshell, release, Linux, with the settings of the window. Medians of the page's thread, before and after. The two builds are the fork at `52c01cd1` without and with this change.

| Position | Runs of each | Billion instructions | Script time, s | Peak memory, MiB |
| ---: | ---: | ---: | ---: | ---: |
| **78** | 4 | **48.0 to 39.9** | **7.8 to 6.6** | 1,868 to 1,800 |
| 28 | 3 | 121.4 to 121.4 | 13.5 to 13.7 | 1,032 to 1,047 |
| 94 | 3 | 13.1 to 13.1 | 2.7 to 2.7 | 902 to 898 |
| 99 | 3 | 103.9 to 103.0 | 30.5 to 32.9 | 1,264 to 1,235 |
| 26 | 3 | 104.2 to 103.6 | 9.0 to 9.1 | 648 to 645 |
| 14, runs with less work | 2 and 1 | 191.3 to 191.2 | 17.1 to 17.3 | 1,040 to 1,048 |
| 14, runs with more work | 1 and 2 | 228.0 to 228.9 | 22.5 to 22.2 | 1,079 to 1,060 |

- **At 78 the ranges do not touch:** 47.8 to 49.0 against 39.3 to 40.2 billion instructions, and 7.6 to 8.7 against 6.2 to 6.9 s.
- **14 does one of two amounts of work,** about 191 or 228 billion instructions, with either build. So its runs are split by that, and a loss below a few per cent cannot be ruled out there.
- **99 never comes to rest** and ends at the limit of 120 s, and the machine was busier in its later runs (load up to 13). Its times (28.6 to 34.3 against 30.9 to 37.7 s) cannot show whether a few per cent were lost.
- **An earlier series** compared the fork at `0ed6a42e` with the change before it had the bound on sources: 50.1 to 41.3 billion instructions at 78. In it 26 first looked 5 % slower on a busy machine. With the old build measured twice the means of eight runs were 9.16 s, 9.17 s for the same program again, and 9.16 s with the change.
- One run of 99 was repeated because another program ran beside it.
- Every run: [`same-text.tsv`](../../measurements/boa-speed/same-text.tsv).

## What was checked

- **Every copy is held against a fresh compile** in a build with debug assertions. The tests of the engine and 100,000 random programs of each of six kinds ran like that without a difference. A fault that was planted on purpose is found at once.
- **On real pages too:** about 54,000 copies at positions 78, 26 and 14, none differed.
- Tests of the parser, the syntax tree, the engine and the runtime: 2,784 passed, none failed.
- Test262 with `-O`: 45,173 passed before and after, no panic, and no test differs (against the fork at `52c01cd1`).
- 37 faults planted one at a time: 29 are caught, among them all seven in the two limits and their counting. Two of the other eight guard each other, and both together are caught. Four are second guards behind another rule. Two cost only time.

- Random module declarations, 160,000, by the reviewer: the same verdicts as before and as V8.

**Not checked:** Windows and live visits.

## What is left at 78

The parse of whole scripts is the largest step now, 0.64 s. 15 of the 40 million code units belong to scripts that the thread has read before. Their check is kept, their parse is not; that would be about 0.25 s, or 4 % of the script time (an estimate, not built).
