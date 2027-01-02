<!-- Copyright (c) Preck.Dev

     This Source Code Form is subject to the terms of the Mozilla Public
     License, v. 2.0. If a copy of the MPL was not distributed with this
     file, You can obtain one at https://mozilla.org/MPL/2.0/. -->

# 200 target sites: which functions their pages ask for and do not get

- **Date:** 1 and 2 January 2027
- **Issue:** #2704
- **Sites:** positions 1 to 200 of [`compatibility-target-sites.csv`](compatibility-target-sites.csv), the front page and one page behind it. Sites are named by their position.
- **Tools:** [`missing-functions/`](missing-functions/). **All tables:** [`missing-functions/counts.md`](missing-functions/counts.md)

**In short.** 32 of the 200 sites refuse at least one of the two browsers as a robot and are not counted. Of the other 168, 132 look the same as in Firefox on the first screen, 22 miss a part, 5 cannot be used, 2 stay empty, and on 2 the second page did not load. Five sites gave nothing to compare.

What is asked for most is not what hurts most. `requestIdleCallback` is missing on 133 sites and no broken site could be traced to it. A page that is lost in the network, a heading that becomes a black box, and a limit in the parser are each seen on a few sites and cost the person the page or its main words. Section 2 is sorted by that, not by the counts.

## 1. What a person sees

| Verdict | Sites | Positions |
| --- | ---: | --- |
| The same, or another version of the page | 132 | the rest |
| A part is missing | 22 | 4, 22, 29, 31, 33, 45, 52, 53, 55, 61, 78, 80, 99, 155, 156, 157, 163, 168, 172, 177, 184, 198 |
| Unusable: an error or a dialogue in place of the page | 5 | 26, 47, 91, 140, 171 |
| Nothing | 2 | 173, 180 |
| The second page did not load | 2 | 36, 130 |
| Nothing to compare | 5 | 20, 51, 71, 117, 118 |
| Refuses us as a robot, not Firefox | 14 | 37, 38, 46, 54, 64, 88, 89, 102, 134, 167, 174, 176, 186, 196 |
| Refuses both | 15 | 57, 62, 86, 122, 123, 127, 138, 139, 162, 164, 178, 183, 189, 190, 199 |
| Refuses Firefox only | 3 | 56, 175, 191 |

The verdict comes from the words and pictures on the first screen (`judge` in `count.py`). Where the pictures told something else, the verdict in [`verdicts.tsv`](missing-functions/verdicts.tsv) takes its place.

## 2. The twenty that matter most

"Sites" is out of 168. "First screen" means that a refused rule matches something on the first screen; it does not mean that a person sees a difference. Sizes: S is days, M one to two weeks, L more; they are estimates from reading. "Shown" in the column for the cause means shown by a small page of our own beside Firefox; everything else is by reading the code.

| | What | Sites | What a person sees | Cause | Size | Servo |
| ---: | --- | --- | --- | --- | --- | --- |
| 1 | Loads that end in "client error (SendRequest)" | pages of 36, 82, 119, 130; single requests on 48, 161 | Our error page in place of the site | Open. The reason that the HTTP library gives is dropped (`from_hyper_error`). First write it down; then repeat a GET once when a connection that was used before is closed (#2786) | M | Issue 49979 had the same message for another reason, closed |
| 2 | `background-clip: text` with `-webkit-text-fill-color` | 66 and 68 | The main heading of 31 and 52 is a solid black box, two words of 4 a coloured one | Both are refused; clipping to text is not drawn. The fill colour alone would make words vanish on the 42 sites that set it transparent (#2756) | M | Pull request 47601, open |
| 3 | A page that is being left cannot use its own window | `SecurityError` on 18; an error about `null` on 22, 60, 77 and probably 99, 135 | Nothing at once. What a page saves or sends at that moment is lost | Shown: `pagehide`, `visibilitychange` and `unload` cannot read `window.x`, also when the next page is of the same origin (#2755). Mended on `dev` after these visits (#2762); not counted again | S | Ours |
| 4 | The parser stops at 10,000 links in one expression | 180 possibly | 180 stays white | The limit is shown: a sum or a list of 11,000 fails, Firefox takes 30,000. **That it stops 180 is not shown**; only the message is the same (#2788) | open | Ours (Boa) |
| 5 | Pictures that arrive and cannot be decoded | 172, 198 | Empty frames in place of every picture | Suspected: AVIF, for which we have no decoder. The bytes were not looked at (#2804) | M | Not looked for |
| 6 | `visualViewport` | 60 | 159, 171, 172: one maker's measuring script ends, and its wrappers around the page's own calls throw afterwards | Switched off (`dom_visual_viewport_enabled`) (#2790) | S to M | Issue 41341, a first version is in |
| 7 | IndexedDB | 84 | Scripts end on 11, 13, 22, 78 | In the engine, switched off (#2759) | M | In the engine |
| 8 | `Element.checkVisibility` | 29 | Scripts end on 13, 28, 33, 130, 153, 154 | Missing (#2789) | S | Nothing found |
| 9 | Loaded pictures with a height of 0 | 155, and 156, 157 look the same | A list of goods without its pictures | A layout fault, cause open (#2805) | open | Not looked for |
| 10 | `word-break: break-word` | 134, first screen 68 | Counted only | Refused; a TODO in layout (#2757) | S | Issue 43682 |
| 11 | `backdrop-filter` | 122, first screen 38 | Counted only: text behind a bar stays sharp | Drawn already, switched off (#2758) | S | In, rest in 49419 |
| 12 | `performance.measure` from `fetchStart` | 55 | About 200 errors on two pages | Shown: `performance_timing_attribute` does not know the name (#2789) | S | Same code |
| 13 | Two different signs side by side in a class with the flag `v`, as in `/[#&?]/v` | 141 | A whole module of the page does not run | Shown: the check for doubled signs takes any two for a pair (`regress`) (#2787) | S | Ours (Boa) |
| 14 | `requestStorageAccess`, `hasStorageAccess` | 7, and 17 in frames only | Scripts end on 177 | Missing (#2789) | S for an honest "no", M for the whole | Nothing found |
| 15 | `requestIdleCallback`, `navigator.maxTouchPoints` | 133 and 123 | No fault traced to them | Missing (#2760) | S | Issues 31023, 50043 |
| 16 | Scroll snapping | 105, first screen 24 | Counted only: rows of cards stop between two cards | Not compiled into Servo's half of Stylo | L | Issue 7673 |
| 17 | `MediaSource` | 33 of the 145 from 56 on | Films that do not play (#2699) | Missing | L | Issue 40749 is one part |
| 18 | WebGL 2 | 36 | Counted only: maps and 3D pictures | In the engine, switched off | M | Issue 41394 |
| 19 | `zoom` in CSS | 52, first screen 29 | Counted only: wrong sizes | Switched off in Stylo; some of layout knows it | M | Issue 50501, pull request 50504 |
| 20 | Columns and hyphens | 57 and 65, first screen 15 and 22 | Counted only: long lines in place of columns, no breaks within words | Switched off; layout has no columns | L | Not looked for |

**Just behind them.** Service workers (85 sites) and `caches` (49, a script ends on 11) are large and mostly have another way in the page. `arguments.callee.caller` is always `null` on Boa (shown), which fits errors on 22 and 142. Resource times that count as negative end a script on 96; our own page did not show it.

**Causes still open.** 163, 171 and 173 share an error, "right-hand side of 'instanceof' should be an object", in a script that looks like a check against robots. I did not read further in it. Windows as the keys of a `WeakMap`, which it uses, work on our own page. The reasons for 26, 47, 78, 80 and 91 are not known.

## 3. Asked for often, and not worth a ticket for that

- **`scrollbar-width`, `scrollbar-color`** (140 and 66 sites): we draw no scroll bars inside a page, so there is nothing to hide or colour.
- **`resize`** (134): most say `none`, and we draw no handle.
- **`appearance`** (146): most say `none`. Our fields and buttons are drawn by our own style sheet, which a page can change. I saw no fault from it, and did not look for one field by field.
- **`::-moz-placeholder`, `::-webkit-input-placeholder`, `-moz-` and `-webkit-box-` properties:** old names beside the ones of the standard.
- **`navigator.webdriver`, `oscpu`, `buildID`, `InstallTrigger`, `PaintRequestList`, `SVGPointList` and the like:** scripts that list what a browser has. The count says that they looked, not that they need it.

## 4. How it was done

Our browser is a release build of `dev` 0d0436f9f0 on Boa, started as servoshell with the window's settings; beside it Firefox 162.0.2 with a new profile for each visit. Both ran without a screen on a Linux machine in a European data centre, three browsers at a time. Each site was opened three times, by the same link to the second page:

1. in Firefox;
2. in ours;
3. in ours with a probe (`probe.js`) that runs before the page's scripts and writes down which names they ask for and do not get. In this visit the page's style sheets are read as they were sent, and the engine is asked which rules it refuses.

"Missing" means that Firefox has it and we do not. Six pages were opened once more in ours for the causes. Nobody signed in, no dialogue was answered, and no check against robots was touched.

## 5. What this cannot say

- **One visit is one visit.** Many sites show two visitors two versions of a page.
- **Nobody used the sites.** Faults that appear after the consent dialogue, in a menu or while a film plays are not here.
- **"Asks for" is not "needs".** A script that asks and has another way is counted like one that stops.
- **200 sites are not 200 makers.** 13 are search pages of one maker and 9 are shops of another. The column "Makers" in the tables counts such sites once.
- **Pictures that come late look like missing ones.** 5, 53 and 130 had empty frames in the count and were complete when opened alone. 53 and 130 keep the verdict of the count.
- **Eight sites that count as the same or as "a part" gave no picture of our front page** (22, 45, 49, 50, 149, 160, 169, 194). Their verdict rests on the words alone. Of the second pages I looked only at those that the figures called different.
- **`MediaSource` is counted from position 56 on.** Before that the probe asked for it itself.
- **The list of errors compares two engines' wordings**, so a few may be the same error in Firefox.

## 6. Doing it again

```
export SERVOSHELL=… PRECK_HEADLESS=… FIREFOX=… GECKODRIVER=…
cd docs/measurements/missing-functions
python3 visit.py OUT_DIR --self-test
python3 visit.py OUT_DIR 1-200 --jobs 3 --pictures
python3 count.py OUT_DIR --verdicts verdicts.tsv
```

`OUT_DIR` holds other people's pages, scripts' messages and addresses. It is never committed; `count.py` prints positions only. `verdicts.tsv` belongs to this run, so a new run starts without it.
