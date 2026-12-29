<!-- Copyright (c) Preck.Dev

     This Source Code Form is subject to the terms of the Mozilla Public
     License, v. 2.0. If a copy of the MPL was not distributed with this
     file, You can obtain one at https://mozilla.org/MPL/2.0/. -->

# The whole run of the web platform tests on both builds

- **Issue:** part of [#1817](https://github.com/preck-dev/project-sisu/issues/1817); 10-3 of [milestones 6 to 10](milestone-6.md)
- **Date:** 26 December 2026 and the night to the 27th, on Linux, on GitHub's machines. It was run three times, each time both builds of one commit:

| Run | `dev` at | What it was before or after |
| --- | --- | --- |
| [first](https://github.com/preck-dev/project-sisu/actions/runs/51896766416) | `de77a2ec` | Before structured cloning, transfer and workers |
| [second](https://github.com/preck-dev/project-sisu/actions/runs/51952727397) | `e994666f54` (and one commit that changes only the run's script) | With cloning, transfer, dedicated and shared workers, modules, `postMessage` across origins and buffers |
| [third](https://github.com/preck-dev/project-sisu/actions/runs/52014431101) | `14e250768d6` (pin `2eae9432`) | With module dedicated and shared workers, service workers, windows and `Location` across origins. `WebAssembly` is still off |

- **Belongs to:** [how far it is to the switch](distance.md), section 1, the first two lines of the gate. That page still has the first run's figures.

## 1. In brief

The gate's script counts differently since [pull request 1939](https://github.com/preck-dev/project-sisu/pull/1939) (module dedicated workers): a dedicated `.worker` variant now counts in its directory. **Today's rule** is that one. The **first run's rule** counts every worker variant apart, so only its figures compare with the first run. The second run itself was made before 1939. The third is counted by today's rule only.

| Question | First run (first run's rule) | Second run, first run's rule | Second run, today's rule | Third run, today's rule |
| --- | --- | --- | --- | --- |
| Directories with the gate's 95 % (a directory with fewer than 100 subtests may lack five) | 53 of 96 | 85 of 96 | **86 of 96** | **94 of 96** |
| Directories with a plain share of 95 % or more | 47 | 85 | **86** | **93** |
| Subtests of SpiderMonkey's build that pass on Boa's, all | 1,791,283 of 2,016,713 (88.82 %) | 1,822,098 of 2,017,049 (90.33 %) | **1,886,506 of 2,083,006 (90.56 %)** | **1,889,841 of 2,083,017 (90.72 %)** |
| The same without `wasm/` | 98.11 % | 99.78 % (1,822,086 of 1,826,033) | **99.78 %** (1,886,484 of 1,890,596) | **99.95 %** (1,889,819 of 1,890,607) |
| Worker variants counted apart | 0 of 79,835 | 71,286 of 79,740 | 6,878 of 13,783 | 13,227 of 13,783 |
| Tests that end as `CRASH` on Boa only | 5 | 14 | 14 | 5 |
| `CRASH` on both builds; on SpiderMonkey's only | 32; 12 | 34; 2 | 34; 2 | 30; 4 |

**Below 95 % in the third run: two directories.**

| Directory | On Boa's, of SpiderMonkey's | Missing | Why |
| --- | ---: | ---: | --- |
| `wasm/` | 22 of 192,410 (0.01 %) | 192,388 | `WebAssembly` is off on Boa ([#1952](https://github.com/preck-dev/project-sisu/issues/1952), [#1953](https://github.com/preck-dev/project-sisu/issues/1953)) |
| `import-maps/` | 369 of 394 (93.65 %) | 25 | One test, `data-driven/resolving.html?scopes-exact-vs-prefix.json`, ends as `CRASH` on Boa; it passed in the second run ([#2041](https://github.com/preck-dev/project-sisu/issues/2041)) |

`focus/` has 25 of 30 (83.33 %) and meets the gate only by the floor: 4 subtests of `focus-event-after-switching-iframes.sub.html` and 1 of `activeelement-after-nested-loses-focus.html`.

Of the worker variants in the third run, dedicated ones pass at 64,619 of 66,054, shared ones at 6,904 of 7,188 and service worker ones at 6,323 of 6,595. Counted apart, two directories are far below, both for `WebAssembly`: `content-security-policy/` (2 of 54) and `wasm/` (2 of 492). The gate's script does not count them in their directory.

**In the second run, the 10 directories below** by today's rule waited for module shared workers ([#1951](https://github.com/preck-dev/project-sisu/issues/1951)), windows of another origin ([#1821](https://github.com/preck-dev/project-sisu/issues/1821)), service workers ([#1957](https://github.com/preck-dev/project-sisu/issues/1957)) and WebAssembly ([#1952](https://github.com/preck-dev/project-sisu/issues/1952), [#1953](https://github.com/preck-dev/project-sisu/issues/1953)), and some for the module dedicated workers that came after the run (section 2). `cookiestore/` reaches 95 % only with service workers, which are off by default.

**The crashes went up in the second run.** Two are a test of `encoding/` that ends the process, mended in our Boa. In the other 12 the browser did not answer at the end of the test's time (section 3).

Of the worker variants in the second run, dedicated ones pass at 64,408 of 65,957 and shared ones at 6,878 of 7,188. Service worker variants pass at 0 of 6,595.

## 2. The directories below 95 %

Every directory that was below in the first run, and the six that met the gate by the floor. **This table is by the first run's rule,** so that its two shares compare; bold is below by that rule. **The last column is the third run by today's rule,** which also counts the dedicated `.worker` variants; "(floor)" meets the gate only because a directory with fewer than 100 subtests may lack five. By today's rule `fetch/` is above (7,575 of 7,955, 95.22 %). The first run's "waiting for" names milestones: 6a buffers, 6c modules, 6d structured cloning, 6e windows of another origin, 7 workers, 8 WebAssembly.

| Directory | First run: share | Waiting for, first run | SpiderMonkey now | Of those on Boa now | Share now | Third run, today's rule |
| --- | ---: | --- | ---: | ---: | ---: | ---: |
| `wasm/` | 0.00 % | 8: 191,003, 6d: 1, 6c: 1 | 191,016 | 12 | **0.00 %** | **0.01 %** |
| `referrer-policy/` | 10.53 % | 6d: 6,056, 6e: 710, 7: 674, 6c: 354, 6d or 6e: 22 | 8,736 | 8,086 | **92.55 %** | 100.00 % |
| `content-security-policy/` | 62.59 % | 7: 825, 6d: 283, base64: 65, 8: 31, 6e: 14, 6c: 9, 6d or 6e: 6, not known: 2, others: 1 | 3,304 | 2,663 | **80.59 %** | 98.14 % |
| `workers/` | 4.24 % | 7: 891, 6d: 53, 6e: 4 | 990 | 746 | **75.35 %** | 100.00 % |
| `trusted-types/` | 74.20 % | 6c: 617, 7: 182, 6d: 115, others: 5, 6d or 6e: 1, base64: 1 | 3,566 | 3,533 | 99.07 % | 99.85 % |
| `fetch/` | 82.96 % | 6d: 490, 6c: 196, 7: 84, not known: 78, 6e: 23, 6d or 6e: 20, too slow: 6 | 5,267 | 4,887 | **92.78 %** | 99.96 % |
| `touch-events/` | 13.43 % | 6d: 799 | 923 | 923 | 100.00 % | 100.00 % |
| `cookies/` | 24.78 % | 6d: 777, 6e: 3 | 1,037 | 982 | **94.69 %** | 100.00 % |
| `IndexedDB/` | 46.32 % | 6d: 644, 7: 8, 6e: 4, 6d or 6e: 1 | 1,224 | 1,199 | 97.95 % | 100.00 % |
| `mixed-content/` | 74.37 % | 6d: 271, 7: 228, 6c: 20, 6d or 6e: 2 | 2,033 | 1,874 | **92.17 %** | 100.00 % |
| `pointerevents/` | 60.86 % | 6d: 445 | 1,137 | 1,137 | 100.00 % | 100.00 % |
| `import-maps/` | 3.29 % | 6c: 314, 6d: 66, 7: 1 | 394 | 393 | 99.74 % | **93.65 %** |
| `upgrade-insecure-requests/` | 56.10 % | 7: 242, 6d: 54, 6e: 15, 6d or 6e: 2 | 713 | 534 | **74.89 %** | 100.00 % |
| `preload/` | 72.57 % | 6d: 195, 6c: 48, 6d or 6e: 2, not known: 1 | 898 | 896 | 99.77 % | 100.00 % |
| `webmessaging/` | 15.38 % | 6d: 150, 6e: 18, 7: 15, 6d or 6e: 4 | 223 | 221 | 99.10 % | 100.00 % |
| `streams/` | 91.73 % | 6d: 104, 7: 6, 6a: 5, 8: 4 | 1,439 | 1,432 | 99.51 % | 99.63 % |
| `domparsing/` | 90.35 % | 6d: 90 | 933 | 933 | 100.00 % | 100.00 % |
| `acid/` | 0.00 % | 6d: 88 | 88 | 88 | 100.00 % | 100.00 % |
| `fullscreen/` | 60.53 % | 6d: 88 | 223 | 223 | 100.00 % | 100.00 % |
| `close-watcher/` | 19.00 % | 6d: 80, 6e: 1 | 100 | 100 | 100.00 % | 100.00 % |
| `xhr/` | 94.88 % | 7: 44, 6d: 25, 6d or 6e: 5, 6e: 3 | 1,506 | 1,505 | 99.93 % | 100.00 % |
| `secure-contexts/` | 7.50 % | 6d: 36, 7: 23, 6d or 6e: 11, 6e: 4 | 80 | 69 | **86.25 %** | 100.00 % |
| `uievents/` | 73.70 % | 6d: 66 | 251 | 251 | 100.00 % | 100.00 % |
| `cookiestore/` | 83.48 % | 6d: 25, 7: 20, 6e: 9 | 327 | 306 | **93.57 %** | 100.00 % |
| `screen-wake-lock/` | 3.57 % | 6d: 54 | 56 | 56 | 100.00 % | 100.00 % |
| `FileAPI/` | 94.07 % | 6e: 38, 6d: 6, 7: 5, 6a: 4 | 894 | 853 | 95.41 % | 99.74 % |
| `cors/` | 87.85 % | 6e: 46, 6d: 1 | 387 | 386 | 99.74 % | 100.00 % |
| `x-frame-options/` | 71.15 % | 6d: 24, 6e: 18, 7: 3 | 156 | 153 | 98.07 % | 100.00 % |
| `infrastructure/` | 75.16 % | 6d: 35, 6e: 2, not known: 1 | 153 | 151 | 98.69 % | 100.00 % |
| `encoding-detection/` | 58.33 % | 6d: 30 | 72 | 72 | 100.00 % | 100.00 % |
| `clipboard-apis/` | 75.00 % | 6d: 29 | 116 | 116 | 100.00 % | 100.00 % |
| `intersection-observer/` | 91.31 % | 6d: 14, 6d or 6e: 11, 6e: 4 | 335 | 335 | 100.00 % | 100.00 % |
| `notifications/` | 75.00 % | 6d: 23, 7: 1 | 96 | 93 | 96.87 % | 100.00 % |
| `focus/` | 23.33 % | 6d: 15, 6d or 6e: 5, 6e: 3 | 30 | 22 | **73.33 %** | 83.33 % (floor) |
| `subresource-integrity/` | 91.60 % | 6d: 22 | 262 | 262 | 100.00 % | 100.00 % |
| `largest-contentful-paint/` | 81.08 % | 6d: 20, 7: 1 | 110 | 109 | 99.09 % | 100.00 % |
| `eventsource/` | 81.48 % | 7: 20 | 108 | 108 | 100.00 % | 100.00 % |
| `old-tests/` | 41.17 % | 6d: 20 | 34 | 34 | 100.00 % | 100.00 % |
| `inert/` | 79.72 % | 6d: 15 | 74 | 74 | 100.00 % | 100.00 % |
| `resource-timing/` | 94.09 % | 6d: 10, 7: 4 | 237 | 234 | 98.73 % | 100.00 % |
| `geolocation/` | 88.57 % | 6d: 12 | 105 | 105 | 100.00 % | 100.00 % |
| `permissions/` | 91.46 % | 6d: 6, 7: 1 | 82 | 82 | 100.00 % | 100.00 % |
| `paint-timing/` | 91.54 % | 6d: 5, others: 1 | 71 | 71 | 100.00 % | 100.00 % |
| `container-timing/` | 91.42 % (floor) | | 35 | 35 | 100.00 % | 100.00 % |
| `contenteditable/` | 71.42 % (floor) | | 7 | 7 | 100.00 % | 100.00 % |
| `hr-time/` | 91.48 % (floor) | | 47 | 47 | 100.00 % | 100.00 % |
| `page-visibility/` | 93.10 % (floor) | | 29 | 29 | 100.00 % | 100.00 % |
| `reporting/` | 92.59 % (floor) | | 27 | 27 | 100.00 % | 100.00 % |
| `visual-viewport/` | 88.57 % (floor) | | 33 | 33 | 100.00 % | 100.00 % |

### What the 10 missed in the second run

**By today's rule,** so with the dedicated `.worker` variants; the figures differ from the table above. Subtests, by what they wait for:

| Directory | Missing | Needed for 95 % | Module dedicated workers (came with [1939](https://github.com/preck-dev/project-sisu/pull/1939)) | Module shared workers ([#1951](https://github.com/preck-dev/project-sisu/issues/1951)) | Service workers ([#1957](https://github.com/preck-dev/project-sisu/issues/1957)) | Windows of another origin ([#1821](https://github.com/preck-dev/project-sisu/issues/1821)) | WebAssembly ([#1952](https://github.com/preck-dev/project-sisu/issues/1952), [#1953](https://github.com/preck-dev/project-sisu/issues/1953)) | Other |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| `content-security-policy/` | 672 | 506 | 285 | 283 | 33 | 2 | 62 | 7 |
| `cookies/` | 55 | 4 | 0 | 0 | 0 | 55 | 0 | 0 |
| `cookiestore/` | 21 | 4 | 0 | 0 | 20 | 1 | 0 | 0 |
| `focus/` | 8 | 7 | 0 | 0 | 0 | 7 | 0 | 1 |
| `mixed-content/` | 159 | 58 | 80 | 68 | 0 | 11 | 0 | 0 |
| `referrer-policy/` | 650 | 214 | 494 | 156 | 0 | 0 | 0 | 0 |
| `secure-contexts/` | 11 | 7 | 0 | 0 | 0 | 11 | 0 | 0 |
| `upgrade-insecure-requests/` | 179 | 144 | 88 | 88 | 0 | 3 | 0 | 0 |
| `wasm/` | 192,388 | 182,768 | 0 | 0 | 0 | 0 | 192,388 | 0 |
| `workers/` | 285 | 218 | 171 | 107 | 0 | 1 | 0 | 6 |

If each of these parts came and its tests then passed, the directories at 95 % by today's rule would be:

| After | Directories that come above | Total |
| --- | --- | ---: |
| Module dedicated workers (on `dev`, not measured) | `mixed-content/`, `referrer-policy/` | 88 of 96 |
| Module shared workers | `content-security-policy/`, `upgrade-insecure-requests/`, `workers/` | 91 |
| Windows of another origin | `cookies/`, `focus/`, `secure-contexts/` | 94 |
| Service workers | `cookiestore/` | 95 |
| WebAssembly | `wasm/` | 96 |

**Service workers hold a line of the gate.** Point 7-5 of [the plan](milestone-6.md) lets them be refused, because they are off by default. The tests switch them on, and `cookiestore/` cannot reach 95 % without them.

**WebAssembly is off on Boa** (`dom_webassembly_boa_enabled`) until a module is compiled off the page's thread ([#1890](https://github.com/preck-dev/project-sisu/issues/1890), [pull request 1933](https://github.com/preck-dev/project-sisu/pull/1933)). So the run says nothing about how much of 8-2 passes. After that: `Memory`, `Table`, `Global`, `externref`, tags, exceptions and the streaming forms (8-3 in [#1952](https://github.com/preck-dev/project-sisu/issues/1952), 8-4 and 8-5 in [#1953](https://github.com/preck-dev/project-sisu/issues/1953)).

**How sure this is.**

- Module workers: by the test's path (`worker-module`, `worker-import`) or the message "starting a worker is not written". In `workers/modules/` also by the test's name.
- Service workers: by the test's name, or by the message of the registration that is refused.
- Windows of another origin: the browser's message or output names it for `cookies/`, `secure-contexts/`, `focus/` (except `focus-event-after-switching-iframes`) and `mixed-content/`. For that test, two of `upgrade-insecure-requests/` and one of `content-security-policy/inheritance/` it was read from the test.
- "Other", 14 subtests: one wrong column in a report of the content security policy and five wrong places of an error in an imported script of a worker ([#1956](https://github.com/preck-dev/project-sisu/issues/1956)), one that is likely [#1930](https://github.com/preck-dev/project-sisu/issues/1930) (`SharedWorker-constructor.html`, by reading), and 7 not known (`to-javascript-parent-initiated-parent-csp.html` 4, the two `reporting-api-...-worker-import` tests 2, `focus/activeelement-after-nested-loses-focus.html` 1, whose frames are of the same origin).
- A part that is there may fail for another reason. Only the next run shows it.

The 86 directories that meet the gate were not sorted by cause.

**The six that met the gate only by the floor in the first run** lacked these 17 subtests; all pass now:

| Directory | SpiderMonkey | Of those on Boa | Tests with the missing subtests | Waiting for |
| --- | ---: | ---: | --- | --- |
| `container-timing/` | 35 | 32 | `tentative/iframe-isolation-same-origin.html`, `tentative/containertiming-continue-after-pointermove.html`, `tentative/iframe-isolation-cross-origin.sub.html` | 6d: 2, 6e: 1 |
| `contenteditable/` | 7 | 5 | `anchor-contenteditable-navigate.html`, `anchor-active-contenteditable.html` | 6d: 2 |
| `hr-time/` | 47 | 43 | `timeOrigin.html` (2), `window-worker-timeOrigin.window.html`, `navigation-start-post-before-unload.html` | 7: 3, 6d: 1 |
| `page-visibility/` | 29 | 27 | `unload.html`, `unload-bubbles.html` | 6d: 2 |
| `reporting/` | 27 | 25 | `same-origin-same-site-credentials.https.sub.html`, `cross-origin-same-site-credentials.https.sub.html` | 6d: 1, 6e: 1 |
| `visual-viewport/` | 35 | 31 | `resize-event-order.html` (2), `viewport-scale-clamped.html`, `page-and-offset-in-iframe.html` | 6d: 4 |

## 3. The crashes, the issues filed, and the smaller causes

### `CRASH` on Boa only, third run

The browser gave no answer within 22 seconds in each. All end without a `CRASH` on SpiderMonkey's build in this run. None was run again alone for this page.

| Test | SpiderMonkey's build | Subtests lost | Issue |
| --- | --- | ---: | --- |
| `_webgl/conformance/rendering/multisample-corruption.html` | `OK` | 27 | [#561](https://github.com/preck-dev/project-sisu/issues/561): measured as slow (below) |
| `_webgl/conformance2/rendering/vertex-id-large-count.html` | `OK` | 13 | [#561](https://github.com/preck-dev/project-sisu/issues/561): measured as slow (below) |
| `html/browsers/the-window-object/window-reuse-in-nested-browsing-contexts.tentative.html` | `OK` | 1 | [#1955](https://github.com/preck-dev/project-sisu/issues/1955): not a fault of this test or of Boa. The runner could not close a window that the test before had left loading ([`refused-reads.md`](../process-split/wpt-multiprocess/suite-sandbox/refused-reads.md)); on SpiderMonkey's build another test got the `CRASH`. Alone it ends in under a second |
| `html/semantics/scripting-1/the-template-element/template-for/template-for-complexity.html` | Runs out of time | 1 | [#1955](https://github.com/preck-dev/project-sisu/issues/1955): too slow in a debug build, on both engines. Alone it took 14.9 to 15.0 s on SpiderMonkey's build, and on Boa's 16.7 to 17.0 s on one machine and 11.9 to 12.5 s on another (three runs each; the engines were not compared on the same machine); its limit is 10 s, and the runner gives up at 22 s. The time is parsing and making nodes, much of it in `servo-script`, which debug builds do not optimise: with `opt-level = 1` for it and 3 for `servo-script-bindings` the test took 4.6 s and ended as `OK`, but a build takes 387 s instead of 168 s ([#2030](https://github.com/preck-dev/project-sisu/issues/2030)). In the second run it crashed on both builds |
| `import-maps/data-driven/resolving.html?scopes-exact-vs-prefix.json` | `OK` | 25 | [#2041](https://github.com/preck-dev/project-sisu/issues/2041): not known |

Twelve of the second run's 14 do not end as `CRASH` on Boa only any more: the two `encoding/` tests, `cross-origin-objects.html`, `turboshake`, `span-limits`, `microtasks/basic.any`, `shader-uniform-packing-restrictions` and `has-complexity` end with a result, `many-slots-crash` and `commitStyles-crash` pass, and `NodeList-static-length-getter-tampered-1` and `-3` crash on both builds. `window-reuse-in-nested-browsing-contexts` and `vertex-id-large-count` still do.

### `CRASH` on Boa only, second run

| Test | What happened | Subtests lost | Where it is |
| --- | --- | ---: | --- |
| A test of `encoding/` and its `.worker` variant | The process ends; mended in our Boa | 4 and 4 | Comes with [pull request 1945](https://github.com/preck-dev/project-sisu/pull/1945) |
| `html/browsers/origin/cross-origin-objects/cross-origin-objects.html` | No answer after 72 s | 94 | #1821, its first directory |
| `WebCryptoAPI/modern-algos/digest/turboshake.https.any.html` | No answer after 72 s | 135 | [#1955](https://github.com/preck-dev/project-sisu/issues/1955) |
| `html/semantics/tabular-data/processing-model-1/span-limits.html` | No answer after 72 s | 6 | [#1955](https://github.com/preck-dev/project-sisu/issues/1955) |
| `html/semantics/scripting-1/the-script-element/module/dynamic-import/microtasks/basic.any.html` | No answer after 22 s | 3 | [#1820](https://github.com/preck-dev/project-sisu/issues/1820), [#1955](https://github.com/preck-dev/project-sisu/issues/1955) |
| `html/browsers/the-window-object/window-reuse-in-nested-browsing-contexts.tentative.html` | No answer after 22 s | 1 | [#1821](https://github.com/preck-dev/project-sisu/issues/1821), [#1955](https://github.com/preck-dev/project-sisu/issues/1955) |
| `dom/nodes/NodeList-static-length-getter-tampered-1.html` and `-3.html` | No answer after 72 s; on SpiderMonkey's build they run out of time too | 0 and 1 | Measured as slow ([#1998](https://github.com/preck-dev/project-sisu/issues/1998), [#2030](https://github.com/preck-dev/project-sisu/issues/2030), [`proxies.md`](proxies.md), section 5) |
| `custom-elements/many-slots-crash.html` | No answer after 22 s; passes on SpiderMonkey's build | 0 | [#1955](https://github.com/preck-dev/project-sisu/issues/1955) |
| `web-animations/interfaces/Animation/commitStyles-crash.html` | No answer after 22 s; passes on SpiderMonkey's build | 0 | [#1955](https://github.com/preck-dev/project-sisu/issues/1955) |
| `_webgl/conformance/glsl/misc/shader-uniform-packing-restrictions.html`, `_webgl/conformance2/rendering/vertex-id-large-count.html` | No answer, as in the first run | 182 and 13 | Measured as slow (below, [#561](https://github.com/preck-dev/project-sisu/issues/561)) |
| `css/selectors/invalidation/has-complexity.html` | No answer after 22 s; runs out of time on SpiderMonkey's build | 1 | Measured as slow (below) |

Whether the tests of [#1955](https://github.com/preck-dev/project-sisu/issues/1955) are slow or stand still was not measured: none was run again alone.

Of the other three of the first run, `preload/modulepreload.html` and `sandbox-inherited-from-required-csp.html` now end as `OK`, and `multisample-corruption.html` as `TIMEOUT`.

### Filed from this run

| Issue | What | Subtests |
| --- | --- | --- |
| [#1951](https://github.com/preck-dev/project-sisu/issues/1951) | A module does not start as a shared worker: `new SharedWorker("w.js", {type: "module"})` throws `NotSupportedError` | 702 in five directories |
| [#1957](https://github.com/preck-dev/project-sisu/issues/1957) | Service workers do not start: `register()` is refused. Point 7-5 of the plan | 102 in three directories, and 6,595 of service worker variants |
| [#1952](https://github.com/preck-dev/project-sisu/issues/1952), [#1953](https://github.com/preck-dev/project-sisu/issues/1953) | The rest of milestone 8, and `WebAssembly` switched on | 192,388 in `wasm/`, 62 in `content-security-policy/`, part of which [#1890](https://github.com/preck-dev/project-sisu/issues/1890) and 8-2 should bring |
| [#1955](https://github.com/preck-dev/project-sisu/issues/1955) | The browser stops answering, or is too slow, in eight tests | 146; six of the tests, 142 subtests, are in no other issue ([#1820](https://github.com/preck-dev/project-sisu/issues/1820) and [#1821](https://github.com/preck-dev/project-sisu/issues/1821) hold the other two) |
| [#1956](https://github.com/preck-dev/project-sisu/issues/1956) | Two wrong places in error reports: the column of a blocked `eval` (17, not 13), and the place of a syntax error in an imported script | 1 and 5 |

The place of the second: a worker calls `importScripts("bad.js")`, and `bad.js` has a syntax error. The error names the file, line and column of the `importScripts(` call, not those of the error in `bad.js`. It shows in `workers/Worker-nested-importScripts-error.html` (1 subtest), and by today's rule in the `.worker` variants of `report-error-same-origin.sub.any.js` and `report-error-setTimeout-same-origin.sub.any.js` (4).

Named and not waited for: the pin with the globals of gone pages ([#1889](https://github.com/preck-dev/project-sisu/issues/1889), [pull request 1945](https://github.com/preck-dev/project-sisu/pull/1945)) and dates ([#1919](https://github.com/preck-dev/project-sisu/issues/1919), [#1932](https://github.com/preck-dev/project-sisu/issues/1932)).

### Smaller causes of the first run

`ArrayBuffer.prototype.transfer` (718 subtests of `WebCryptoAPI/` in the first run) is there now: the directory has 99.60 %. None of the missing subtests of the 10 directories waits for the base64 methods ([#1892](https://github.com/preck-dev/project-sisu/issues/1892)).

**Tests that run out of time** in the first run on Boa and not on SpiderMonkey, with no missing part named in their messages or output: the review counted 95. Most have frames of another origin or in a sandbox. They were not counted again. These stood out, and the list may not be complete ([#1893](https://github.com/preck-dev/project-sisu/issues/1893), the last one [#1895](https://github.com/preck-dev/project-sisu/issues/1895)):

| Test | Seconds on SpiderMonkey's build | On Boa's | Subtests lost |
| --- | ---: | ---: | ---: |
| `fetch/content-encoding/`, the three `big-*-body` tests | 1.6 to 2.6 | over 15 | 6 |
| `_webgl/`, six tests | 0.8 to 6.9 | 10.3 to 18.7 | 331, in four of the six |
| `encoding/encodeInto-tail-unmodified.any.html` | 1.3 | 16.0 | 0 |
| `css/selectors/invalidation/has-complexity.html` | 9.6 | 15.7 | 0 |
| `_mozilla/mozilla/promise.html` | 0.3 | 10.2, with no output at all | 4 |
| `WebCryptoAPI/algorithm-discards-context.https.window.html` | 0.4 | 10.3 | 12 |

The last one is a fault of its own: its output says `invalid scope analysis: duplicate lexical declaration`, as in no other test of the run. The others were looked at one by one:

### Slow, or standing still

Measured for [#1893](https://github.com/preck-dev/project-sisu/issues/1893) on 26 December, each test alone, with five or ten times its limit. "Optimised" is a release build without link-time optimisation; its figures are all from one machine. The debug builds ran on GitHub's machines.

| Test | Build | Seconds on SpiderMonkey's build | On Boa's | What it is |
| --- | --- | ---: | ---: | --- |
| `big-br-body`, `big-gzip-body`, `big-zstd-body` | optimised | 0.5, 0.5, 0.7 | 12.7, 13.0, 11.8 before; **1.1, 1.2, 1.0** now | Slow, mended (below) |
| `multisample-corruption` | optimised | 4.3 | not done after 60 | Slow |
| `out-of-bounds-uniform-array-access` | optimised | 12.2 | not done after 55 | Slow |
| `vertex-id-large-count` | optimised | 2.1 | 43.9 | Slow |
| `shader-uniform-packing-restrictions` | optimised | 4.6 | 20.1 | Slow |
| `draw-static-webgl-to-multiple-canvas-test` | optimised | 0.4 | 23.8 | Slow |
| `draw-webgl-to-canvas-test` | optimised | 0.4 | 19.9 | Slow |
| `glsl-function-texture2dprojlod` | optimised | 0.4 | 27.8 | Slow |
| `gl-object-get-calls` | optimised | 2.0 | 4.8 | Slow |
| `uniform-default-values` | optimised | 0.8 | 36.5 | Slow |
| `encodeInto-tail-unmodified.any.html` | debug | 0.7 | 12.3 | Slow: its subtest passes, but its limit is 10 seconds. Where the time goes was not measured |
| `has-complexity` | debug | 8 | 24.9 | Slow; where the time goes was not measured |
| `sandbox-inherited-from-required-csp` | debug | 0.4 | does not end | Stands still: two frames of another origin may not call `parent.postMessage`, so the message that the test waits for never comes ([#1821](https://github.com/preck-dev/project-sisu/issues/1821)) |
| `promise.html` | debug | 0.3 | does not end | Stands still: the test's own interface, `TestBinding`, rejects a promise that the page's script made, and our layer over Boa settles only promises that the browser made ([#1923](https://github.com/preck-dev/project-sisu/issues/1923)) |

**The large bodies.** A byte stream moves its reader's buffer to a new `ArrayBuffer` at every read. Our Boa reported the moved bytes to the garbage collector as new memory, so with a buffer above 16 MiB each move ran a whole collection. Bytes that only move are no longer reported. A body of 27 MB, read with a `byob` reader in 3,296 reads, took 10.6 seconds in an optimised build and takes 0.3; SpiderMonkey's build takes 0.12.

**Seven of the nine WebGL tests** go through every pixel of a picture in a loop of script. In the samples of the optimised build the script thread was at 91 to 100 %, in Boa's interpreter, and the WebGL thread at 10 % or less. That is the speed of the interpreter ([#561](https://github.com/preck-dev/project-sisu/issues/561)).

**Why the other two are slow was not measured,** and they are no measure of the interpreter:

- `shader-uniform-packing-restrictions` builds many small shader programs. The script thread was busy, but each of the four samples found it somewhere else: waiting for the WebGL thread to create a shader, translating a shader, adding an element to the page, replacing text in a string.
- `gl-object-get-calls` asks WebGL for the values of its objects and reads no pixels. Only the debug build was sampled, because the optimised one was done too soon. The script thread was in the layer between script and the browser's WebGL methods, and the constellation's thread was at 30 and 70 %.

**For the three WebGL tests in the list of five, `CRASH` means slow.** While their script runs, the page cannot answer the test runner. With the longer limit they end as `OK` or `TIMEOUT`. `has-complexity` is slow too: alone, with its ordinary limit, it ended as `CRASH`.

**`sandbox-inherited-from-required-csp` is not slow.** Alone it ended as `TIMEOUT`, with its ordinary limit and with the longer one. Why it ended as `CRASH` in the whole run is not known.

## 4. What this does not say

1. **Each run was made once for each build.** Tests that time out can differ from run to run, so the five crashes of the third run, and with them `import-maps/`, may come out differently another time. Only the tests in the table under "Slow, or standing still" were run again for this page, after the first run.
2. **A test that gets its missing part may fail for another reason afterwards.** Only the next run shows it.
3. **Reference tests without script are left out.** They have the same status on both builds ([`reftests-on-boa.md`](reftests-on-boa.md)).
4. **Linux only.** All three runs used debug builds, in which Boa itself is optimised. The table under "Slow, or standing still" names the build in each row.

## 5. How to repeat it

[`measure/whole_run.sh`](measure/whole_run.sh) is a job by hand ([Jobs by hand](../../checks/jobs-by-hand.md)) in as many parts as it is given: of 24, 10 run SpiderMonkey's build and 14 Boa's. In the second run a part took 28 to 53 minutes, and the run 67; in the third, 27 to 44 minutes, and the run 85, with a wait for machines. In the first, with four parts, Boa's took up to 3 hours and 29 minutes.

```sh
git push origin HEAD:refs/heads/job/whole-run
gh workflow run job.yml --ref job/whole-run -f commit="$(git rev-parse HEAD)" \
  -f script=docs/design/boa-swap/measure/whole_run.sh -f system=linux -f minutes=150 -f parts=24
gh run download <run> --dir results
python3 docs/design/boa-swap/measure/wpt_both_builds.py --sm results/*/sm-*.log.gz --boa results/*/boa-*.log.gz \
    --every-directory --least 95 --causes 45
```

It prints the shares, the crashes, and the causes that the messages name, by today's rule. For the first run's rule, take the script as it was at `e994666f54`. The causes in the browser's output and in the tests' sources were looked up beside it.
