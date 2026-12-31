<!-- Copyright (c) Preck.Dev

     This Source Code Form is subject to the terms of the Mozilla Public
     License, v. 2.0. If a copy of the MPL was not distributed with this
     file, You can obtain one at https://mozilla.org/MPL/2.0/. -->

# The way to the first usable moment, at two sites

- **Status:** measured at `dbeb78715c`, **before [pull request 2470](https://github.com/preck-dev/project-sisu/pull/2470)**. That one landed the same day and holds step 1 and the first part of step 2 of [section 5](#5-what-to-do), for the wheel ([its design](../wheel-without-script.md)). What it brings at these sites is not measured yet. Step 3 is not taken up.
- **Date:** 31 December 2026
- **Issue:** [#561](https://github.com/preck-dev/project-sisu/issues/561). It follows a trial of the whole browser on Windows. There position 100 moved under the wheel after 10.5 and 16.2 s with Boa, after 1.6 and 2.8 s with SpiderMonkey; position 53 after 8.6 and 10.2 s against 5.6 and 4.5.
- **Tools and figures:** [`measurements/boa-speed/first-usable/`](../../measurements/boa-speed/first-usable/README.md).

**In short.** What follows is the browser before 2470, unless it says otherwise.

- **Position 100 is painted after half a second and then hardly moves under the wheel for eight more.** Its script thread is busy 98 to 99 % of the time until second 10, and six tasks make up nearly nine tenths of that. The longest, 3.1 s, is React making the page live, in one piece.
- **Nothing of this is needed to read or scroll the page.** The wheel waited only because the browser asked the script thread before each notch, although nothing on this page could prevent the scrolling. Scrolled without asking (a trial), the page moves from the first picture on, with the same engine. Since 2470 `dev` does not ask on such a page.
- **The answer to a notch waited twice.** Once until the wheel event ran, and then again behind all waiting tasks before Paint was told. Without the second wait the longest wait at 100 would fall from 4.7 to about 3.0 s and the mean wait from 1.6 to 0.8 s (worked out from the visits, not measured). 2470 takes the second wait away for the wheel; that helps pages that do listen to it. Touch, clicks and keys still go the old way.
- **Position 53 is another case.** Its scripts build the page, so there is nothing to scroll for about 3 s. Mostly a faster engine helps there.
- **No single function is the cause at 100.** The first three have 8 % of the script time together. The largest gains are in the browser, not in the engine.

## 1. What was measured

Both sites were recorded once and replayed without a network ([how](../../measurements/boa-speed/replay/README.md)), on Linux, without a window, each visit cut after 25 s. The browser is `dev` at `dbeb78715c` with the pin `af9f2752`, built with a recorded profile. Three visits for each site and each way, in turns, on 31 December 2026; tables give the median and, in brackets, the least and the most. A visit that began or ended with a load above 6 (16 processors) was repeated, three times at most; other people's work ran on the machine.

- **The wheel is turned by one notch every 0.3 s**, down and up in turns, from the start on. A notch has its answer when Paint has moved the page, or has been told what became of the wheel event. **"Wait" is the time from the notch to that answer.**
- **The browser says what its script threads do:** each task, each script and each picture, with begin, end and processor time.
- **A replay is not the trial on Windows.** The servers' answers come at once, so scripts that arrive one after the other over a network arrive together here, and the times are shorter than in the trial. Nothing was measured again on Windows.

## 2. Position 100: painted after half a second, still for eight more

The HTML that the server sends already holds the page: 2,321 words, 444 links, 40 pictures. The first picture is there after 0.5 s (0.4 to 0.6).

Then the script thread is busy almost without a break:

| Begins, s | Takes, s | What | Needed to read and scroll? |
| ---: | ---: | --- | --- |
| 0.4 | 0.6 | The page's own deferred scripts, all in one task | no |
| 1.1 | **3.1** (3.1 to 3.4) | React makes the page live, first part | no; needed for buttons and menus that scripts work |
| 4.5 | **1.5** (1.4 to 1.7) | The same, second part | the same |
| 6.0 | 0.35 | The same, third part | the same |
| 6.4 | **2.1** (1.9 to 2.1) | A tag manager (advertising and statistics), started by a timer | no |
| 8.9 | 1.1 (1.0 to 1.2) | The script that builds the cookie question | no, but the question covers most of the page when it comes |

- **A few long tasks hold the page, not a chain of short ones.** These six are 86 to 89 % of the thread's busy time until the last of them ends.
- **The browser cannot break the largest.** React does it in one call that does not give way (by reading the page's script: `hydrateRoot`, outside a transition). A script that runs cannot be interrupted for another without changing what it sees.
- **It is not a timer that comes too late.** The tag manager's timer waits its turn behind React, but its work is 2 s long wherever it stands.
- **It is not the async scripts either.** Those before the first picture take 0.1 to 0.25 s together.
- **The wheel does not cause it.** In two visits without a notch the long tasks were there all the same.
- **What the thread does,** by samples until about second 10 (two visits): running scripts 68 to 70 %, collections 11 to 12 %, reading scripts 7 to 8 %, style and layout 3 to 4 %, regular expressions and the DOM about 3 % each.

### Why the wheel waited

This is the state at `dbeb78715c`, before 2470:

1. **Every notch waited for the script thread,** also on a page where no listener could prevent the scrolling. At 100 there is no such listener.
2. **The answer waited a second time.** The wheel event runs with the next picture, and that comes right after the long task: waiting input already goes before other tasks. But the answer was then queued as a new task **behind everything that waited already** (`notify_embedder_that_events_were_handled`), and often the next long task was there. In one visit an event ran at 1.17 s, and Paint had the answer at 4.64 s.

The second is a third of the longest wait and half of the mean:

| Position 100 | As it was | If the answer went at once |
| --- | ---: | ---: |
| Longest wait of a notch, s | 4.7 (4.7 to 5.4) | 3.0 (3.0 to 3.4) |
| Mean wait, first picture to second 12, s | 1.6 (1.6 to 2.0) | 0.8 (0.8 to 0.95) |
| Notches that waited over 0.45 s, of 38 | 27 (27 to 31) | 20 (20 to 23) |

"If the answer went at once" is worked out from the same visits: the answer is taken to arrive when the wheel event has run. It is not a measurement of 2470.

**What [pull request 2470](https://github.com/preck-dev/project-sisu/pull/2470) changed** ([design](../wheel-without-script.md)):

- **The first cause, for whole documents:** Paint scrolls at once in a document that never had a `wheel` listener that is not passive. 100 is such a page, so its wait should be gone, as in the trial of [section 4](#4-what-the-browser-could-let-go-first).
- **The second cause, for the wheel:** where such a listener exists, the answer goes to Paint as soon as the event has run. The first wait, for the running task, stays there.

## 3. Position 53: the page itself comes late

Here scripts build what is seen. A first picture is there after 0.4 to 0.8 s, but the wheel first moves something after 3.2 s (3.0 to 3.4). The tasks are shorter:

| Begins, s | Takes, s | What |
| ---: | ---: | --- |
| 0.3 to 0.4 | 0.4 to 0.5 | The first of the page's own scripts |
| 1.1 to 1.3 | 0.2 | React |
| 2.0 to 2.1 | 0.5 to 0.6 | The cookie question's script |
| 3 to 6 | 0.2 to 0.4 each | The page's own scripts: answers of the server, timers |

| Position 53 | As it was | If the answer went at once |
| --- | ---: | ---: |
| Longest wait of a notch, s | 0.50 (0.42 to 0.59) | 0.49 (0.41 to 0.55) |
| Mean wait, first picture to second 12, s | 0.09 (0.06 to 0.11) | 0.05 (0.04 to 0.07) |

- **Scrolling at once brings little here:** there is nothing to scroll before the scripts have run, and after that a notch rarely waits half a second.
- **Some elements at 53 have a listener that can prevent the wheel.** Each visit as it was adds four, all to a `div`: two after 1.2 to 1.4 s and two more after 2.9 to 3.2 s. Whether the later two are on the same elements was not recorded. By the page's script they are most likely on the tracks of its own scroll bars, not on the content (read, not checked in the page). The rule of 2470 is for the whole document, so 53 asks the script thread again from the first of them on; to gain there it has to know the place under the pointer.
- **What remains is the pace of the engine.** This page needs its scripts before it is a page.

## 4. What the browser could let go first

Trials in a throwaway build, switched on one by one:

| Way | Longest wait at 100, s | Longest wait at 53, s | Cookie question's script has run at 100, s | at 53, s |
| --- | ---: | ---: | ---: | ---: |
| As it was | 4.7 (4.7 to 5.4) | 0.50 (0.42 to 0.59) | 10.0 (9.9 to 10.8) | 2.6 (2.5 to 2.7) |
| Scrolled without the script thread | **0** | 0.47 (0.41 to 0.53) | 10.2 (9.3 to 10.4) | 2.8 (2.6 to 3.2) |
| One script for each task | 5.1 (5.0 to 5.9) | 0.79 (0.66 to 0.79) | **4.9 (1.7 to 5.6)** | 3.5 (3.2 to 3.9) |
| The same, and the parser takes a break after 50 ms | 5.1 (4.1 to 5.7) | 0.82 (0.43 to 0.88) | 5.5 (5.4 to 8.9) | 3.5 (3.5 to 4.1) |
| All three | **0** | 0.54 (0.54 to 1.04) | 5.2 (1.6 to 11.2) | 3.6 (3.2 to 3.8) |

At 53 the trial goes back to asking the script thread as soon as the first listener is there.

- **Scrolling without the script thread** takes the whole wait away at 100, from the first picture on. The scripts take as long as before; the wheel no longer notices. This is [#2467](https://github.com/preck-dev/project-sisu/issues/2467); 2470 has it for documents without such a listener.
- **One script for each task** does not shorten the longest wait at 100, because the longest task is one call, **and at 53 it makes it longer: 0.79 s (0.66 to 0.79) in place of 0.50 (0.42 to 0.59).** It does change what comes first. The cookie question is made by three scripts, each fetched by the one before. At 100 as it was, the first just misses its turn before React and waits behind it, and the next wait behind later tasks. With one script for each task the question's script had run five seconds earlier by the median, **but at 53 about one second later**. The five seconds are not steady: of the nine visits at 100 with this switch on (the last three rows), seven had run it after 1.6 to 5.6 s, and two only after 8.9 and 11.2 s, about as late as without it. Over a real network the scripts arrive at other times. So it is not taken up.
- **Breaks in the parser** add nothing to that at these two sites.
- **Less urgent scripts later: not tried.** At 100 the first five seconds are the page's own React, not third parties. Putting off the tag manager would shorten the time until all is quiet, not the first long wait, and the browser would have to guess which script matters.
- **A click still waits for the script thread,** up to the longest task. No order of tasks changes that; only a faster engine does.

## 5. What to do

By gain for effort. The gains are those at 100 in the replay, against the browser before 2470.

| | Step | Gain | Effort | State |
| ---: | --- | --- | --- | --- |
| 1 | **Tell Paint at once when an input event has run,** not in a task behind all others | For the wheel: longest wait 4.7 to 3.0 s, mean wait halved (worked out); it counts on pages with a listener, step 2 does more on the others. For touch, clicks and keys not looked at | Small: one place in `document_event_handler.rs` | **Built for the wheel** (2470). Left: touch, clicks and keys, if their answers allow it ([#2467](https://github.com/preck-dev/project-sisu/issues/2467)) |
| 2 | **Scroll without the script thread** where no listener can prevent it, by the place under the pointer | The whole wait: 4.7 to 0 s | Middle: Paint has to know the place | **Built for whole documents** (2470). Left: areas, which 53 needs, the limit of 400 ms, and touch ([#2467](https://github.com/preck-dev/project-sisu/issues/2467)) |
| 3 | **One script for each task, tried at ten sites or more** | The cookie question at 100 five seconds earlier by the median, but not in two of nine visits. **Cost at 53:** the question one second later, and the longest wait up from 0.50 to 0.79 s | The change is small, the trial is the work | **Not taken up:** it makes the longest wait at 53 worse (0.50 to 0.79 s), and its gain at 100 is not steady |
| 4 | **`test` without building the match,** and without a second, wider copy of a one-byte text | At most 0.3 to 0.45 s of 10 to 13 | Small, in the fork | [#2481](https://github.com/preck-dev/project-sisu/issues/2481) |
| 5 | **`slice`, `concat` and `filter` of an ordinary array** without asking for `constructor` and `species`; `Object.keys` from the shape in one go | At most 0.4 s of 13, and 0.17 for `Object.keys` | Small, in the fork | [#2481](https://github.com/preck-dev/project-sisu/issues/2481) |

Step 2 changes what a person feels at 100, and the part that does it is in `dev` since 2470; step 1 does the same, in part, for pages with a listener. What is left of both helps other pages and other input. Steps 4 and 5 are a few per cent at most and are here because they are cheap.

**Left out on purpose:** `for`-`in` over small objects. It was the slowest of the small loops below, and `dev` has a short way for it since pull request 2469, which is newer than this measurement. At 100 that saved 1.2 % of the cycles, within the spread.

## 6. The three functions with the most time at 100

Counted in one visit with a build that measures each function (without a recorded profile, so slower), until the tag manager and the cookie question are done: 13.3 s of script.

**No function stands out.** The first three have 8 % together, the first 30 have 36 %, and it takes 100 of 1,941 to reach 60 %.

| | Function | Time, s | Calls | Why it is slow on Boa |
| ---: | --- | ---: | ---: | --- |
| 1 | A compiler's helper that sets one property of a copy (Babel) | 0.37; 0.81 with the two small functions that turn the name into a key | 400,000 | **Calls.** Each property costs at least three calls of functions of one line |
| 2 | The test whether a property's name is a path (lodash) | 0.36; 0.55 with its caller | 113,000 | **Regular expressions,** more than half of it: one or two for each name, on a few letters |
| 3 | One step of the tag manager's own small interpreter | 0.34; 0.49 with its wrapper | 133,000 | **`slice` of an array of a few elements** in each step, then `apply` |

What the pieces cost, in nanoseconds for one round of a small loop, the empty loop taken off. Medians of three runs in turns, at a load of 6: the browser of section 1, and Node 22 with `--jitless`.

| | Boa | V8 without its compilers | Times |
| --- | ---: | ---: | ---: |
| Call a function of one line | 71 | 11 | 6 |
| `k in object` | 54 | 4 | 14 |
| `/^\w*$/.test("two")`, matches | 555 | 89 | 6 |
| `/\./.test("two")`, does not match | 205 | 24 | 9 |
| `slice(1)` of four elements | 404 | 24 | 17 |
| `f.apply(a, three)` | 292 | 38 | 8 |
| `Object.keys` of five | 440 | 17 | 26 |
| `filter` of an empty array | 261 | 17 | 15 |
| `for`-`in` over five, before pull request 2469 | 1,735 | 58 | 30 |

By reading the code of the pin:

- **`test` does all the work of `exec`.** It looks up `exec` and calls it, and that builds the whole array of the match with its texts; `test` then only asks whether there is one. A text of one-byte letters is also turned into two-byte letters first.
- **`slice` asks everything that the standard names:** `constructor`, then `Symbol.species` through a getter, then `Array` as a constructor, then each element by a read and a definition of a property. For an ordinary array whose prototype is untouched, a copy would do.
- **`Object.keys`** lists all keys and then looks each one up again to see whether it is enumerable.

**Read these as ceilings, not promises.** In that visit all `exec` and `test` together took 0.46 s of the 13.3; `slice`, `concat`, `filter` and the getter for `species` 0.38 s; `Object.keys` 0.17 s. And [cycles count, not instructions](../boa-speed.md#where-the-cycles-go-at-57-and-89): each change has to show itself in a replay.

## 7. How sure this is

- **Measured:** the tasks, the waits, the trials, the times of functions and small loops. Three visits for each way are few; the times of the functions come from one visit.
- **Worked out, not measured:** the gain of step 1. **Nothing here was measured with 2470,** neither at 100 nor at 53. That measurement, by replay and on Windows, is open in [#2467](https://github.com/preck-dev/project-sisu/issues/2467).
- **By reading only:** why React does not give way, what the listeners at 53 are on, and what `test`, `slice` and `keys` do.
- **Not looked at:** Windows, `--multiprocess`, frames that scroll by themselves, touch, and a real network. The trial for the wheel is one flag for the whole program and is not fit to land.
- **The replay does not explain all of the 8.6 and 10.2 s at 53 on Windows.** Here the page moves after about 3 s. How much of the rest is the network and how much the machine was not measured.
