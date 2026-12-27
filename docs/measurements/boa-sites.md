<!-- Copyright (c) Preck.Dev

     This Source Code Form is subject to the terms of the Mozilla Public
     License, v. 2.0. If a copy of the MPL was not distributed with this
     file, You can obtain one at https://mozilla.org/MPL/2.0/. -->

# 50 target sites on SpiderMonkey and on Boa

- **Date:** 26 December 2026
- **Issue:** [#1830](https://github.com/preck-dev/project-sisu/issues/1830), the first run; milestone 10 of [the plan for Boa](../design/boa-swap.md)
- **Commit:** `fbfedb339` of `dev`, built twice with `--release`: as it is (SpiderMonkey) and with `--features boa`
- **Sites:** positions 1 to 50 of [`compatibility-target-sites.csv`](compatibility-target-sites.csv). Sites are named by their position.
- **Scripts:** [`boa-sites/`](boa-sites/)

**In short, third run** (commit `e994666f54`, [section 6](#6-the-third-run)). Of the first 50 sites, **43** now show on Boa what they show on SpiderMonkey (14, then 22), **1** shows the page with something missing (14, 12), **1** shows nothing of it (12, 7) and **none** ends in a crash page on arrival (4, 4). Of positions 51 to 100, measured for the first time, **36** look the same, 8 show the same block, error or human-check page in both, and 6 are held up or have no picture. On one of the 36, following a link crashes the page.

**In short, second run** (commit `9874f6cf381`, [section 5](#5-the-second-run)). On Boa, **22** of the 50 sites now show what they show on SpiderMonkey (14 before), **12** show the page with something missing (14), **7** show nothing of it (12) and **4** still end in a crash page. Structured cloning is no longer named anywhere; module scripts and windows of another origin now hold up the most sites.

**In short, first run.** On Boa, 14 of the 50 sites show what they show on SpiderMonkey, and 4 show the same block page, error page or human check in both. 14 show the page with something missing, 12 show nothing of it (blank or placeholders), 4 end in a crash page, and for 2 there is no picture to judge. Of the 32 that are held up, the console names structured cloning on 23 and module scripts on 11. Where a page does look the same, the median time until it can be used is the same.

## 1. How it was done

| | |
| --- | --- |
| Browser | `servoshell`, started by `preck-headless` with content processes and the window's settings, driven over WebDriver; 1280x800 |
| Machine | Linux without a graphics card, with an address in the European Union (so sites ask for consent) |
| Visits | Three for each site in each build, the two builds one after the other, the first one changing with each round. Three sites at a time |
| First visit | A picture 12 s after the page is usable; then the consent dialogue, the menu, the search field and a link |
| Usable | The first time from which the page has text or controls and answers within a second three times in a row, at most 60 s. A visit in which a script thread panicked never counts as usable |

To repeat it, from the root of a checkout on Linux (it builds both and visits; the output holds other people's pages and names, so it stays out of the repository):

```sh
bash docs/measurements/boa-sites/run.sh OUT
```

**What this cannot say.**

- Pages change from visit to visit. "What a person sees" was judged from one picture of each build.
- A cause is what the console names. It is not proven to be the only thing in the way: the next fault may show once it is mended.
- A page of placeholders with links counts as usable (22, 25, 26), so read the times beside the verdicts.
- The machine was also building other things, so single times are rough.
- Signing in, sound and playing films were not tried. On positions 9, 11, 19, 30 and 48 photographs and films were hidden.

## 2. Time until usable

On the 14 sites that show the same page in both builds, the median is **4.5 s on SpiderMonkey and 4.5 s on Boa**. Boa was more than a second sooner on 1 and more than a second later on 3. Nothing here says that Boa's speed holds up any of these page loads; script-heavy work after the load was not measured.

Never usable within 60 s: positions 20 and 46 on SpiderMonkey; on Boa also 2, 3, 4, 8, 14, 23, 28, 33, 36, 37, 38, 39 and 49.

## 3. Causes

Counted over the 32 sites that are held up (in part, nothing, crash or no picture). A site can have several causes. "Alone" means no other cause of this table is named in its console. The last column counts all 50 sites, also those that look right.

| | Cause | Open issue | Held-up sites | Alone | All sites |
| --- | --- | --- | --- | ---: | ---: |
| A | writing a structured clone is not written | [#916](https://github.com/preck-dev/project-sisu/issues/916) (6d) | **23**: 2, 3, 4, 12, 15, 16, 18, 21, 22, 23, 24, 26, 27, 29, 33, 35, 36, 37, 38, 40, 44, 48, 49 | 12 | 33 |
| B | module scripts and `import()` are not written | [#1820](https://github.com/preck-dev/project-sisu/issues/1820) (6c) | **11**: 5, 16, 18, 23, 25, 32, 34, 39, 44, 45, 49 | 4 | 14 |
| C | panic: `unwrap` on `None` in `Document::asap_script_loaded` | [#1866](https://github.com/preck-dev/project-sisu/issues/1866) | **2**: 8, 49 | 1 | 2 |
| D | panic: `unwrap` on `None` in `PendingInOrderScriptVec::loaded` | [#1866](https://github.com/preck-dev/project-sisu/issues/1866) | **2**: 28, 33 | 1 | 2 |
| E | `TypeError: cannot redefine property` (of `fetch` and of names the site's scripts share) | [#1867](https://github.com/preck-dev/project-sisu/issues/1867) | **4**: 14, 24, 29, 40 | 1 | 4 |
| F | `TypeError: not a callable function`, not looked into | [#1867](https://github.com/preck-dev/project-sisu/issues/1867) | **5**: 18, 22, 24, 29, 40 | 0 | 6 |
| G | workers are not written | [#1827](https://github.com/preck-dev/project-sisu/issues/1827) (7) | **3**: 26, 34, 44 | 0 | 3 |
| H | `SecurityError` on a window of another origin | [#1821](https://github.com/preck-dev/project-sisu/issues/1821) (6e) | **2**: 32, 40 | 0 | 4 |

- **A first.** It is alone on 12 held-up sites, among them the two that show a blank page in place of a human check (37, 38).
- **C and D** are crashes that SpiderMonkey's build did not have in any visit. Both are in the engine's bookkeeping of scripts that have arrived. 8, 28 and 33 crashed in all three visits, 49 in two. What leads to them was not looked into. [#1816](https://github.com/preck-dev/project-sisu/issues/1816) is about how a panicking script thread ends, not about these two.
- **E** is all that the console says on 14, which stays blank.
- Once each and not looked into: `class constructor cannot be invoked without 'new'` (2), `Maximum call stack size exceeded` (18), `invalid scope analysis: duplicate lexical declaration` (28), `cyclic object value` (30), `requestIdleCallback is not defined` (50). They are listed in [#1867](https://github.com/preck-dev/project-sisu/issues/1867) too.
- **WebAssembly:** no console message of the 50 front pages names it. That does not show that none of them needs it.
- `indexedDB is not defined` appears in both builds and is no difference between them.

## 4. The 50 sites

"SM" is SpiderMonkey. Times are the median of three visits in seconds; `-` is never. Errors are the distinct console errors of all three visits, SM / Boa; a message that the browser both printed and logged counts once. The letters are the causes of section 3 that the Boa build's console names.

| Site | Shows on Boa | What a person notices | Run 2 | Run 3 | SM s | Boa s | Errors | Causes |
| ---: | --- | --- | --- | --- | ---: | ---: | --- | --- |
| 1 | yes |  | yes | yes | 4.8 | 3.1 | 0 / 3 | A H |
| 2 | no | only grey placeholders | no: only grey placeholders | yes | 3.1 | - | 0 / 2 | A |
| 3 | no | blank | no: blank | yes | 4.2 | - | 1 / 1 | A |
| 4 | no | stays on the start-up logo | part: the cookie dialogue is missing | yes | 3.5 | - | 2 / 1 | A |
| 5 | part | the cookie banner is missing | part: the cookie banner is missing | yes | 3.2 | 3.1 | 1 / 2 | B |
| 6 | as SM | a block page in both | as SM | as SM: a block page in both | 1.6 | 1.5 | 0 / 0 |  |
| 7 | yes |  | yes | yes | 2.5 | 2.5 | 0 / 0 |  |
| 8 | crash | crash page | crash | yes | 3.2 | - | 1 / 1 | C |
| 9 | yes |  | yes | yes | 5.0 | 4.9 | 2 / 4 | A B |
| 10 | yes |  | yes | yes | 3.2 | 2.8 | 0 / 2 | A |
| 11 | yes |  | yes | yes | 4.1 | 4.4 | 5 / 5 | A |
| 12 | part | no consent dialogue, much less text | yes | yes | 4.4 | 4.0 | 1 / 1 | A |
| 13 | yes |  | yes | yes | 5.0 | 6.7 | 0 / 1 | A |
| 14 | no | blank | no: blank | yes; the page behind a link says something went wrong | 6.4 | - | 5 / 1 | E |
| 15 | part | first screen alike, a tenth of the text | yes | yes | 2.9 | 2.5 | 0 / 2 | A |
| 16 | part | widgets are missing | part: the widgets under the news are missing | yes | 0.5 | 2.7 | 3 / 3 | A B |
| 17 | yes |  | yes | yes | 5.5 | 4.8 | 0 / 0 |  |
| 18 | part | one sign-in button is missing | part: one sign-in button is missing | yes (Boa also shows the cookie banner) | 2.7 | 3.1 | 2 / 5 | A B F |
| 19 | yes |  | yes | yes | 3.9 | 4.2 | 0 / 3 | A B |
| 20 | as SM | error page in both | as SM | as SM: an error page in both | - | - | 0 / 0 |  |
| 21 | part | the sign-up button is below the e-mail field, not beside it | yes | yes | 3.6 | 3.0 | 0 / 1 | A |
| 22 | no | mostly placeholders | no: an error page | no: an error page, and the page then stops answering | 2.9 | 3.0 | 4 / 4 | A F |
| 23 | no | blank | yes | yes | 5.1 | - | 0 / 4 | A B |
| 24 | part | black boxes for the news pictures; a notice and a button are missing | part: the search field is missing | yes | 8.3 | 5.6 | 0 / 7 | A E F |
| 25 | no | only the search field | no: only the search field | yes | 5.1 | 3.2 | 0 / 1 | B |
| 26 | no | header and placeholders | yes | yes | 5.3 | 5.0 | 0 / 6 | A G |
| 27 | ? | no picture: the screenshot timed out | ?: no picture, the screenshot timed out | yes | 3.3 | 3.2 | 1 / 1 | A |
| 28 | crash | crash page | crash | yes | 25.5 | - | 4 / 1 | D |
| 29 | part | black boxes for the news pictures; a notice and a button are missing | part: the search field and a news picture are missing | yes | 8.3 | 5.9 | 0 / 7 | A E F |
| 30 | yes |  | yes | yes | 3.9 | 5.3 | 4 / 5 | A |
| 31 | yes |  | yes | yes | 4.5 | 4.5 | 1 / 2 | A F |
| 32 | part | a pop-up and part of the text are missing | part: a pop-up is missing | yes | 7.0 | 5.9 | 3 / 2 | B H |
| 33 | crash | crash page | crash | yes | 6.8 | - | 2 / 2 | A D |
| 34 | part | first screen alike, less text | part: the footer is missing | yes | 15.6 | 16.0 | 0 / 3 | B G |
| 35 | part | the human check's box is missing | part: the human check's box is missing | part: the human check's box is broken | 2.0 | 0.6 | 6 / 3 | A |
| 36 | no | blank | no: only a spinner | yes | 12.2 | - | 4 / 2 | A |
| 37 | no | a human check in SM, blank on Boa | part: the human check's box is missing | yes (in the repeat visit; the first had no picture) | 0.7 | - | 4 / 1 | A |
| 38 | no | a human check in SM, blank on Boa | part: the human check's box is missing | ?: no picture: the screenshot timed out, on Boa only | 0.8 | - | 4 / 1 | A |
| 39 | no | blank | no: blank | yes | 9.1 | - | 2 / 1 | B |
| 40 | ? | did not answer in 1 visit of 3, so no picture | yes | yes | 23.1 | 10.0 | 4 / 7 | A E F H |
| 41 | yes |  | yes | yes | 4.4 | 4.4 | 0 / 0 |  |
| 42 | yes |  | yes | yes | 2.6 | 2.9 | 0 / 0 |  |
| 43 | yes |  | yes | yes | 6.3 | 7.9 | 2 / 5 | A B H |
| 44 | part | another consent notice, far fewer elements | yes | yes | 11.4 | 10.9 | 18 / 21 | A B G |
| 45 | part | the body under the header looks empty (no SM picture: screenshot timed out) | part: the body under the header looks empty | yes (no picture in either build; judged by text and element counts) | 2.9 | 2.2 | 0 / 1 | B |
| 46 | as SM | a human check in both | as SM | as SM: a human check in both | - | - | 0 / 0 |  |
| 47 | as SM | error page in both | as SM | as SM: an error page in both | 2.4 | 5.1 | 0 / 0 |  |
| 48 | part | first screen alike, less text | yes | yes | 12.2 | 4.5 | 0 / 2 | A |
| 49 | crash | crash page in 2 visits of 3; else the first screen is half empty | crash | yes | 17.4 | - | 0 / 5 | A B C |
| 50 | yes | offers the Windows download, the Linux one on SM | yes | yes (no SM picture; judged by text and element counts) | 6.6 | 7.0 | 1 / 3 | A |

## 5. The second run

26 December 2026, commit `9874f6cf381` of `dev`, after structured cloning, transfer and dedicated workers arrived. Same script, same machine, three visits, pictures judged the same way. The column "Run 2" of section 4 is this run; the columns beside "Run 2" and "Run 3" are the first run's.

| | First run | Second run |
| --- | ---: | ---: |
| The same as on SpiderMonkey | 14 | **22** |
| The same block page, error page or human check in both | 4 | 4 |
| Something missing | 14 | **12** |
| Nothing of it | 12 | **7** |
| Crash page | 4 | 4 |
| No picture to judge | 2 | 1 |

- **Better:** 12, 15, 21, 23, 26, 40, 44 and 48 now look the same; 4, 37 and 38 went from nothing to something missing. No site's verdict got worse.
- **Not comparable one to one:** pages change from day to day. SpiderMonkey's picture timed out on 45 and 50; 50 is judged by its text and element counts, which are equal in both builds.
- **Time until usable:** on the 22 sites that look the same, the median is **4.8 s on SpiderMonkey and 6.0 s on Boa**; Boa was more than a second later on 7 and sooner on 1. The machine was busy with other work.
- **Never usable within 60 s:** 20 and 46 on SpiderMonkey; on Boa also 2, 3, 8, 14, 27, 28, 33, 36, 39 and 49.

### Causes that are left

Counted over the 24 sites that are held up (something missing, nothing, crash or no picture), from the console of all three visits. A site can have several. A cause is what the console names, not proof that nothing else is in the way.

| Cause | Where it stands | Held-up sites | Alone | All sites |
| --- | --- | --- | ---: | ---: |
| Module scripts and `import()` are not written | [#1820](https://github.com/preck-dev/project-sisu/issues/1820) | **9**: 5, 16, 18, 25, 32, 34, 35, 39, 45 | 6 | 14 |
| `TypeError: not a callable function` | [#1821](https://github.com/preck-dev/project-sisu/issues/1821), [#1867](https://github.com/preck-dev/project-sisu/issues/1867) | **8**: 18, 22, 24, 29, 35, 36, 37, 38 | 0 | 12 |
| `SecurityError` on a window of another origin | [#1821](https://github.com/preck-dev/project-sisu/issues/1821) | **7**: 4, 24, 29, 32, 35, 37, 38 | 0 | 11 |
| Crash, `unwrap` on `None` (below) | [#1866](https://github.com/preck-dev/project-sisu/issues/1866), mended after this commit | **4**: 8, 28, 33, 49 | 4 | 4 |
| `Maximum call stack size exceeded` | [#1872](https://github.com/preck-dev/project-sisu/issues/1872) | **4**: 3, 4, 18, 27 | 2 | 4 |
| `TypeError: cannot redefine property` | [#1867](https://github.com/preck-dev/project-sisu/issues/1867) | **4**: 14, 24, 29, 36 | 1 | 5 |
| `cannot convert 'null' or 'undefined' to object`, cause not found | [#1920](https://github.com/preck-dev/project-sisu/issues/1920) | **3**: 24, 29, 36 | 0 | 8 |
| `WebAssembly is not defined` | [#1828](https://github.com/preck-dev/project-sisu/issues/1828) | **2**: 24, 29 | 0 | 2 |
| `undefined is not a function` inside a human check, cause not found | [#1920](https://github.com/preck-dev/project-sisu/issues/1920) | **2**: 35, 38 | 0 | 2 |
| `class constructor cannot be invoked without 'new'` | [#1867](https://github.com/preck-dev/project-sisu/issues/1867) | **1**: 2 | 1 | 1 |
| `RangeError: formatted date cannot be NaN` | [#1919](https://github.com/preck-dev/project-sisu/issues/1919), see below | **1**: 22 | 0 | 1 |

- **Gone:** no console names structured cloning (33 sites before) or workers (3 before).
- **`not a callable function`:** where the line can be read (among others 22, 24, 29 and 36) it is `parent.postMessage(…)` in a frame of another site, the known gap of #1821. On 35, 37 and 38 the script is obfuscated, and on 18 the line was not read.
- **Call depth:** our Boa stops at 512 calls; `f = n => n ? f(n - 1) : 0; f(600)` throws. A pull request raising the limit is open ([#1902](https://github.com/preck-dev/project-sisu/pull/1902)). The sites were not tried with it.
- **The class error on 2** is the site's only one. `(class {}).toString()` gave `function () { [native code] }` on the measured build. It is mended in our Boa fork and arrives with the pin of [#1858](https://github.com/preck-dev/project-sisu/pull/1858).
- **Dates:** `Date.parse` on Boa gives `NaN` for forms that SpiderMonkey reads, for example `Date.parse("2026/12/26")`, `Date.parse("12/26/2026")`, `Date.parse("December 26, 2026 10:00:00")`, `Date.parse("2026-12-26 10:00:00")` and `Date.parse("2026-12-26T10:00:00-0500")`. Formatting such a date throws the error that 22 shows. That this is what 22 runs into is likely, not proven.
- **Merged after the measured commit and not measured here:** [#1888](https://github.com/preck-dev/project-sisu/pull/1888) (the crashes) and [#1873](https://github.com/preck-dev/project-sisu/pull/1873) (`WindowProxy` as a host object, which mends the known cause of `cannot redefine property`).

### The crashes

All four crashed in all three visits, and in none on SpiderMonkey.

| Place | Sites | Visits that crashed |
| --- | --- | --- |
| `Document::asap_script_loaded` | 8, 49 | 3 of 3 each |
| `PendingInOrderScriptVec::loaded` | 28, 33 | 3 of 3 each |

The measured commit does not have the mend. #1888 reports that with it none of 16 visits of these four sites ended in a panic.

## 6. The third run

26 December 2026, commit `e994666f54` of `dev` (Boa pin `81109a9f`), after module scripts, `import()`, a higher limit of call depth and `postMessage` across origins arrived. Same scripts and machine. Positions 1 to 50: three visits, as before. Positions 51 to 100: **one visit each**, so their verdicts and times are weaker. Eleven sites whose result was unclear were visited once more.

**This run is older than the pin `21beefed`** ([#1945](https://github.com/preck-dev/project-sisu/pull/1945): memory, text search, dates). Nothing of that is measured here.

The verdict is about the front page, as before. The consent dialogue, menu, search field and link were pressed, but their pictures were not compared site by site; what is noted about a page behind a link is what was seen while looking into something else. Where a dialogue covers the page, the verdict also rests on text and element counts.

| | Run 1, 1-50 | Run 2, 1-50 | Run 3, 1-50 | Run 3, 51-100 |
| --- | ---: | ---: | ---: | ---: |
| The same as on SpiderMonkey | 14 | 22 | **43** | **36** |
| The same block page, error page or human check in both | 4 | 4 | 4 | 8 |
| Something missing | 14 | 12 | 1 | 2 |
| Nothing of it | 12 | 7 | 1 | 2 |
| Crash page on arrival | 4 | 4 | 0 | 0 |
| No picture to judge | 2 | 1 | 1 | 2 |

- **Time until usable**, on the sites that look the same: positions 1-50 (43 sites), median 5.5 s on SpiderMonkey and 5.9 s on Boa; Boa more than a second later on 21 and sooner on 1. Positions 51-100 (36 sites, one visit), 5.05 s and 6.75 s; later on 22, sooner on 2. The machine was busy with other work.
- **Much slower on Boa** although the page looks the same, for example 36 (8 s and 28 s), 88 (4 s and 19 s), 95 (16 s and 37 s) and 100 (10 s and 31 s). Where the time goes was not looked into here.
- **Never usable within 60 s:** on SpiderMonkey 20, 46, 51, 62, 71, 76, 86, 91; on Boa 14, 20, 28, 46, 51, 61, 62, 71, 82, 86, 91. Of these, 61 on Boa and 76 on SpiderMonkey were usable (after 13.7 s and 5.2 s); they are listed only because the visit crashed later.
- **Gone:** no page crashes on arrival, and no console names structured cloning, workers, unwritten module scripts, `Maximum call stack size exceeded`, `cannot redefine property` or the class error.
- **SpiderMonkey crashed** in the one visit of 76; Boa did not.

### Causes that are left

Ten sites of the 100 are held up: 22, 35, 38, 56, 57, 61, 64, 82, 90, 92 (61 for its link). A cause is what was seen, not proof that nothing else is in the way.

| Cause | Where it stands | Sites |
| --- | --- | --- |
| `new Function(…)` run inside `with` crashes the page (below) | [#1986](https://github.com/preck-dev/project-sisu/issues/1986); the line is unchanged in pin `21beefed` | 61 |
| The page stops answering after it has loaded | [#1987](https://github.com/preck-dev/project-sisu/issues/1987), not reduced | 22, 82 |
| The screenshot of a human-check page times out | [#1987](https://github.com/preck-dev/project-sisu/issues/1987), not reduced | 38, 57, 64 (and 37 in one visit of two) |
| The human check's box is broken | [#1988](https://github.com/preck-dev/project-sisu/issues/1988) | 35 |
| The site's own error page; the console has `not a callable function` and a React error | [#1988](https://github.com/preck-dev/project-sisu/issues/1988), not reduced | 56 |
| Rows of offers are missing, in two visits of two; the console does not say why | [#1988](https://github.com/preck-dev/project-sisu/issues/1988), not reduced | 90 |
| The posts behind the consent dialogue are missing, in two visits of two; the console names `formatted date cannot be NaN` | [#1988](https://github.com/preck-dev/project-sisu/issues/1988); [#1919](https://github.com/preck-dev/project-sisu/issues/1919) was mended after the measured commit; not measured again, and the date is not proven to be the cause | 92 |

- **The crash**, smallest script: `with ({}) { new Function("var g = () => 1; return g()")() }`. SpiderMonkey returns 1. On Boa the page dies with `with binding cannot be local`. A `Function` made while a `with` is running is compiled as if its body were inside the `with` (`builtins/function/mod.rs`, `in_with`), and a call of one of its own variables then reaches that `unreachable!`. The same was tried with `eval` and did not fail.
- **Dates:** 22 and 92, both held up, print `formatted date cannot be NaN`. [#1919](https://github.com/preck-dev/project-sisu/issues/1919) is mended after the measured commit; whether it helps these two was not measured.
- **WebAssembly** is named by 24 and 29, which look right.
- **`SecurityError` on a window of another origin** is still named by 4, 40, 44, 76, 84 and 87. All of them look right.
- **One widget on 1, 66 to 70, 73 and 74** (one company's front pages) stops with an error on Boa only; inside it are `This window is of another origin` and `cannot set non-writable property: message`. The pages look right. Read as part of [#1821](https://github.com/preck-dev/project-sisu/issues/1821), not reduced.
- **The page behind a link:** on 14 it says something went wrong on Boa. The console has a component that failed to load and `IDBIndex is not defined`; not reduced. No Boa visit but the one of 61 panicked.

### The sites of issue 1988, looked at again

26 December 2026, commit `ca2ccadaac` of `dev` (Boa pin `2eae9432`), two visits with each engine, the same scripts, another machine ([#1988](https://github.com/preck-dev/project-sisu/issues/1988)). The tables in this section are as the third run left them.

| Position | Result |
| ---: | --- |
| 14 | Not a difference of Boa: SpiderMonkey's console has the same `IDBIndex is not defined`, and the page behind the link shows the same error page. |
| 35 | Still there: the box of the human check has no styles on Boa. Not reduced; [#2035](https://github.com/preck-dev/project-sisu/issues/2035). |
| 56 | Still there with that pin. The cause and the mend are below. |
| 90 | Gone: the rows of offers are there. In one visit the page behind the link logged `cannot convert 'null' or 'undefined' to object`; SpiderMonkey's visit had pressed another link, so the two were not compared. |
| 92 | No difference seen: the same number of elements on both and nearly the same length of text. The script did not close the consent dialogue, so no picture shows the posts themselves. |

**56.** Boa read `notation: "scientific"` and `"engineering"` of `Intl.NumberFormat` and then ignored them. The smallest script:

```js
new Intl.NumberFormat("en", {
    style: "unit", unit: "bit", unitDisplay: "long", notation: "scientific",
}).format(1e4)  // "1E4 bits"; Boa gave "10,000 bits"
```

The site checks this. When the answer differs, it loads a replacement for `Intl.NumberFormat`, the replacement throws `not a callable function`, and the site shows its error page. Mended in the Boa fork ([Preckster/boa#163](https://github.com/Preckster/boa/pull/163)); **it reaches `dev` with the move of the pin that takes that change.** A build of `ca2ccadaac` with the mend showed the front page in two visits of two, with no such error.

### Positions 51 to 100

One visit each. Times in seconds, `-` is never (for 61 on Boa and 76 on SpiderMonkey: the visit crashed later, after the page had been usable); errors are distinct console errors, SM / Boa.

| Site | Shows on Boa | SM s | Boa s | Errors |
| ---: | --- | ---: | ---: | --- |
| 51 | as SM: an error page in both | - | - | 0 / 0 |
| 52 | yes | 3.7 | 5.7 | 0 / 0 |
| 53 | yes | 5.1 | 7.3 | 0 / 0 |
| 54 | as SM: a human check in both | 5.9 | 13.7 | 6 / 3 |
| 55 | yes | 13.2 | 14.8 | 5 / 4 |
| 56 | no: an error page of the site's own | 8.0 | 10.0 | 2 / 4 |
| 57 | ?: no picture: the screenshot timed out, on Boa only | 0.6 | 2.7 | 4 / 4 |
| 58 | yes | 3.6 | 4.1 | 0 / 0 |
| 59 | yes | 3.7 | 5.2 | 0 / 0 |
| 60 | yes | 4.0 | 15.9 | 3 / 2 |
| 61 | yes; **the page behind a link crashes** | 15.2 | - | 8 / 7 |
| 62 | as SM: a block page in both | - | - | 0 / 0 |
| 63 | yes | 5.2 | 12.2 | 15 / 16 |
| 64 | ?: no picture: the screenshot timed out, on Boa only | 0.9 | 2.2 | 4 / 4 |
| 65 | yes | 2.3 | 1.6 | 5 / 4 |
| 66 | yes | 4.3 | 4.8 | 0 / 1 |
| 67 | yes | 4.1 | 5.0 | 0 / 1 |
| 68 | yes | 4.1 | 5.9 | 0 / 1 |
| 69 | yes | 5.4 | 5.7 | 1 / 1 |
| 70 | yes | 5.8 | 6.1 | 1 / 1 |
| 71 | as SM: a blank page in both | - | - | 1 / 1 |
| 72 | yes | 6.7 | 5.3 | 2 / 3 |
| 73 | yes | 5.6 | 6.2 | 0 / 1 |
| 74 | yes | 4.3 | 4.9 | 0 / 1 |
| 75 | yes | 3.4 | 3.1 | 0 / 0 |
| 76 | yes | - | 4.4 | 0 / 2 |
| 77 | yes | 5.1 | 14.6 | 3 / 2 |
| 78 | yes | 14.7 | 21.9 | 1 / 1 |
| 79 | yes | 5.7 | 7.6 | 2 / 2 |
| 80 | yes | 8.1 | 15.1 | 2 / 2 |
| 81 | as SM: an error page in both | 2.0 | 0.7 | 0 / 0 |
| 82 | no: blank, and the page stops answering | 5.0 | - | 4 / 3 |
| 83 | yes | 4.0 | 10.0 | 2 / 5 |
| 84 | yes | 7.0 | 10.7 | 8 / 9 |
| 85 | yes | 3.8 | 4.3 | 0 / 0 |
| 86 | as SM: a human check in both | - | - | 2 / 2 |
| 87 | yes | 4.8 | 7.7 | 2 / 4 |
| 88 | yes | 4.1 | 19.3 | 0 / 0 |
| 89 | as SM: a human check in both | 5.4 | 12.0 | 1 / 1 |
| 90 | part: the rows of offers are missing | 4.3 | 4.5 | 4 / 1 |
| 91 | as SM: an error page in both | - | - | 0 / 0 |
| 92 | part: the posts behind the consent dialogue are missing | 4.6 | 7.5 | 1 / 2 |
| 93 | yes | 3.8 | 4.1 | 0 / 0 |
| 94 | yes | 13.9 | 14.3 | 0 / 0 |
| 95 | yes | 15.5 | 36.5 | 0 / 0 |
| 96 | yes | 4.3 | 5.6 | 1 / 1 |
| 97 | yes (no SM picture; judged by text and element counts) | 5.0 | 10.5 | 6 / 4 |
| 98 | yes | 3.6 | 4.8 | 2 / 0 |
| 99 | yes | 10.3 | 18.0 | 6 / 6 |
| 100 | yes (the first visit lacked the consent dialogue, the repeat had it) | 10.0 | 30.7 | 6 / 5 |
