<!-- Copyright (c) Preck.Dev

     This Source Code Form is subject to the terms of the Mozilla Public
     License, v. 2.0. If a copy of the MPL was not distributed with this
     file, You can obtain one at https://mozilla.org/MPL/2.0/. -->

# The whole run of the web platform tests on both builds

- **Issue:** part of [#1817](https://github.com/preck-dev/project-sisu/issues/1817); 10-3 of [milestones 6 to 10](milestone-6.md)
- **Date:** 26 December 2026, both builds of `dev` at `de77a2ec`, on Linux, on GitHub's machines ([the run](https://github.com/preck-dev/project-sisu/actions/runs/51896766416))
- **Belongs to:** [how far it is to the switch](distance.md), section 1, the first two lines of the gate

**The run is older than structured cloning (#1836, #1859, #1860) and the first dedicated workers (#1847).** All four are on `dev` since, so today's figures should be better. How much was not measured. `ArrayBuffer.prototype.transfer` (section 3) is in our Boa since, but not yet in the revision that `dev` uses.

## 1. In brief

| Question | Answer |
| --- | --- |
| How many directories have the gate's 95 %? | **47 of 96. 6 more meet the gate by its floor:** a directory with fewer than 100 subtests may lack five, each named ([milestones 6 to 10](milestone-6.md), section 7, point 4; the names are in section 2). So 53 meet the gate, and 43 do not. |
| How much passes in all? | 1,791,283 of the 2,016,713 subtests that pass on SpiderMonkey's build, 88.82 %. Without `wasm/` it is 98.11 %. |
| Why are the 43 below? | **The parts that are missing already have issues:** structured cloning, workers, modules, windows of another origin, WebAssembly. If the tests that wait for them passed, all 43 would be at 95 % or more. |
| Does a directory need an issue of its own? | **No.** Smaller causes have their own (section 3). Only the 43 were sorted by cause, not the 53 that meet the gate. |
| Does a test crash on Boa only? | **Yes, 5** (section 3). 32 more crash on both builds, and 12 on SpiderMonkey's only. |

Worker variants are not in these figures. SpiderMonkey's build passes 79,835 subtests in 3,880 of them, and Boa's none, because no worker started on it. They count from milestone 7 on.

## 2. The directories below 95 %

Subtests that pass on SpiderMonkey's build, how many of those pass on Boa's, and what the missing ones wait for. The numbers are those of the milestones: 6a buffers, 6c modules, 6d structured cloning, 6e windows of another origin, 7 workers, 8 WebAssembly.

| Directory | SpiderMonkey | Of those on Boa | Share | Missing | Waiting for |
| --- | ---: | ---: | ---: | ---: | --- |
| `wasm/` | 191,016 | 11 | 0.00 % | 191,005 | 8: 191,003, 6d: 1, 6c: 1 |
| `referrer-policy/` | 8,736 | 920 | 10.53 % | 7,816 | 6d: 6,056, 6e: 710, 7: 674, 6c: 354, 6d or 6e: 22 |
| `content-security-policy/` | 3,304 | 2,068 | 62.59 % | 1,236 | 7: 825, 6d: 283, base64: 65, 8: 31, 6e: 14, 6c: 9, 6d or 6e: 6, not known: 2, others: 1 |
| `workers/` | 990 | 42 | 4.24 % | 948 | 7: 891, 6d: 53, 6e: 4 |
| `trusted-types/` | 3,571 | 2,650 | 74.20 % | 921 | 6c: 617, 7: 182, 6d: 115, others: 5, 6d or 6e: 1, base64: 1 |
| `fetch/` | 5,267 | 4,370 | 82.96 % | 897 | 6d: 490, 6c: 196, 7: 84, not known: 78, 6e: 23, 6d or 6e: 20, too slow: 6 |
| `touch-events/` | 923 | 124 | 13.43 % | 799 | 6d: 799 |
| `cookies/` | 1,037 | 257 | 24.78 % | 780 | 6d: 777, 6e: 3 |
| `IndexedDB/` | 1,224 | 567 | 46.32 % | 657 | 6d: 644, 7: 8, 6e: 4, 6d or 6e: 1 |
| `mixed-content/` | 2,033 | 1,512 | 74.37 % | 521 | 6d: 271, 7: 228, 6c: 20, 6d or 6e: 2 |
| `pointerevents/` | 1,137 | 692 | 60.86 % | 445 | 6d: 445 |
| `import-maps/` | 394 | 13 | 3.29 % | 381 | 6c: 314, 6d: 66, 7: 1 |
| `upgrade-insecure-requests/` | 713 | 400 | 56.10 % | 313 | 7: 242, 6d: 54, 6e: 15, 6d or 6e: 2 |
| `preload/` | 897 | 651 | 72.57 % | 246 | 6d: 195, 6c: 48, 6d or 6e: 2, not known: 1 |
| `webmessaging/` | 221 | 34 | 15.38 % | 187 | 6d: 150, 6e: 18, 7: 15, 6d or 6e: 4 |
| `streams/` | 1,439 | 1,320 | 91.73 % | 119 | 6d: 104, 7: 6, 6a: 5, 8: 4 |
| `domparsing/` | 933 | 843 | 90.35 % | 90 | 6d: 90 |
| `acid/` | 88 | 0 | 0.00 % | 88 | 6d: 88 |
| `fullscreen/` | 223 | 135 | 60.53 % | 88 | 6d: 88 |
| `close-watcher/` | 100 | 19 | 19.00 % | 81 | 6d: 80, 6e: 1 |
| `xhr/` | 1,506 | 1,429 | 94.88 % | 77 | 7: 44, 6d: 25, 6d or 6e: 5, 6e: 3 |
| `secure-contexts/` | 80 | 6 | 7.50 % | 74 | 6d: 36, 7: 23, 6d or 6e: 11, 6e: 4 |
| `uievents/` | 251 | 185 | 73.70 % | 66 | 6d: 66 |
| `cookiestore/` | 327 | 273 | 83.48 % | 54 | 6d: 25, 7: 20, 6e: 9 |
| `screen-wake-lock/` | 56 | 2 | 3.57 % | 54 | 6d: 54 |
| `FileAPI/` | 894 | 841 | 94.07 % | 53 | 6e: 38, 6d: 6, 7: 5, 6a: 4 |
| `cors/` | 387 | 340 | 87.85 % | 47 | 6e: 46, 6d: 1 |
| `x-frame-options/` | 156 | 111 | 71.15 % | 45 | 6d: 24, 6e: 18, 7: 3 |
| `infrastructure/` | 153 | 115 | 75.16 % | 38 | 6d: 35, 6e: 2, not known: 1 |
| `encoding-detection/` | 72 | 42 | 58.33 % | 30 | 6d: 30 |
| `clipboard-apis/` | 116 | 87 | 75.00 % | 29 | 6d: 29 |
| `intersection-observer/` | 334 | 305 | 91.31 % | 29 | 6d: 14, 6d or 6e: 11, 6e: 4 |
| `notifications/` | 96 | 72 | 75.00 % | 24 | 6d: 23, 7: 1 |
| `focus/` | 30 | 7 | 23.33 % | 23 | 6d: 15, 6d or 6e: 5, 6e: 3 |
| `subresource-integrity/` | 262 | 240 | 91.60 % | 22 | 6d: 22 |
| `largest-contentful-paint/` | 111 | 90 | 81.08 % | 21 | 6d: 20, 7: 1 |
| `eventsource/` | 108 | 88 | 81.48 % | 20 | 7: 20 |
| `old-tests/` | 34 | 14 | 41.17 % | 20 | 6d: 20 |
| `inert/` | 74 | 59 | 79.72 % | 15 | 6d: 15 |
| `resource-timing/` | 237 | 223 | 94.09 % | 14 | 6d: 10, 7: 4 |
| `geolocation/` | 105 | 93 | 88.57 % | 12 | 6d: 12 |
| `permissions/` | 82 | 75 | 91.46 % | 7 | 6d: 6, 7: 1 |
| `paint-timing/` | 71 | 65 | 91.54 % | 6 | 6d: 5, others: 1 |

**How sure the last column is.** `wasm/` aside, 17,393 subtests are missing in these directories:

| Subtests | How the cause was found |
| ---: | --- |
| 13,487 | The test's own messages name the missing part |
| 3,736 | The browser's output during the test names it, or the kind of test and its source show what it uses (a worker, a message from a frame). Another fault may hide behind it |
| 88 | A cause of its own: 66 base64, 9 buffers (6a), 6 too slow, 7 others (the file and the column in a report of the content security policy, how a built-in function is written as text, one time of a first paint) |
| 82 | Not known. 78 of them are in five tests of `fetch/` that open a window |

**The six that meet the gate only by the floor,** with the 17 subtests they lack:

| Directory | SpiderMonkey | Of those on Boa | Tests with the missing subtests | Waiting for |
| --- | ---: | ---: | --- | --- |
| `container-timing/` | 35 | 32 | `tentative/iframe-isolation-same-origin.html`, `tentative/containertiming-continue-after-pointermove.html`, `tentative/iframe-isolation-cross-origin.sub.html` | 6d: 2, 6e: 1 |
| `contenteditable/` | 7 | 5 | `anchor-contenteditable-navigate.html`, `anchor-active-contenteditable.html` | 6d: 2 |
| `hr-time/` | 47 | 43 | `timeOrigin.html` (2), `window-worker-timeOrigin.window.html`, `navigation-start-post-before-unload.html` | 7: 3, 6d: 1 |
| `page-visibility/` | 29 | 27 | `unload.html`, `unload-bubbles.html` | 6d: 2 |
| `reporting/` | 27 | 25 | `same-origin-same-site-credentials.https.sub.html`, `cross-origin-same-site-credentials.https.sub.html` | 6d: 1, 6e: 1 |
| `visual-viewport/` | 35 | 31 | `resize-event-order.html` (2), `viewport-scale-clamped.html`, `page-and-offset-in-iframe.html` | 6d: 4 |

The gate counts top directories. Inside those that meet it there are parts far below, for the same reasons: `html/` has 95.51 %, and `html/browsers/` in it 58.77 %.

## 3. The smaller causes, and the crashes

**The base64 methods of `Uint8Array`** ([#1892](https://github.com/preck-dev/project-sisu/issues/1892))**.** `toBase64` is not in our Boa, and neither are `fromBase64`, `toHex` and `fromHex`. 66 subtests fail in tests that call `toBase64`, 65 of them in `content-security-policy/`. A page that uses it gets `TypeError: not a callable function`.

**`ArrayBuffer.prototype.transfer`: 718 subtests in `WebCryptoAPI/`,** ten times as many as the base64 methods. That directory meets the gate, so it is not in section 2. The 53 directories that meet the gate were not sorted by cause; this one was found in the review, and there may be others. It needs no issue of its own: it is part of 6a-3 ([#1818](https://github.com/preck-dev/project-sisu/issues/1818)). The measured Boa has the method only under its feature `experimental`, which the browser does not switch on. Our Boa has it without the feature since [its pull request 129](https://github.com/Preckster/boa/pull/129); the revision that `dev` uses (`3ff1a02e`) is older than that.

**The five tests that end as `CRASH` on Boa only:**

| Test | What happens |
| --- | --- |
| `preload/modulepreload.html` | A panic in `Document::asap_script_loaded`, the one of [#1866](https://github.com/preck-dev/project-sisu/issues/1866) |
| `_webgl/conformance/glsl/misc/shader-uniform-packing-restrictions.html` | No answer after 72 seconds. SpiderMonkey's build needs 45, so it may only be slow |
| `_webgl/conformance/rendering/multisample-corruption.html` | No answer after 22 seconds; 3 on SpiderMonkey's build |
| `_webgl/conformance2/rendering/vertex-id-large-count.html` | No answer after 22 seconds; 1.3 on SpiderMonkey's build |
| `html/browsers/sandboxing/sandbox-inherited-from-required-csp.html` | No answer after 22 seconds; 0.4 on SpiderMonkey's build. Its frames are refused structured cloning and the window of another origin first |

In the last four nothing panicked: the test runner writes `CRASH` when the browser does not answer it at the end of the time.

**Tests that run out of time** on Boa and not on SpiderMonkey, with no missing part named in their messages or output: the review counted 95. Most have frames of another origin or in a sandbox. These stood out, and the list may not be complete ([#1893](https://github.com/preck-dev/project-sisu/issues/1893), the last one [#1895](https://github.com/preck-dev/project-sisu/issues/1895)):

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

1. **The whole run was made once for each build.** Tests that time out can differ from run to run. Only the tests in the table under "Slow, or standing still" were run again for this page.
2. **A test that gets its missing part may fail for another reason afterwards.** Only the next run shows it.
3. **Reference tests without script are left out.** They have the same status on both builds ([`reftests-on-boa.md`](reftests-on-boa.md)).
4. **Linux only.** The whole run used debug builds, in which Boa itself is optimised. The table under "Slow, or standing still" names the build in each row.

## 5. How to repeat it

[`measure/whole_run.sh`](measure/whole_run.sh) is a job by hand in four parts ([Jobs by hand](../../checks/jobs-by-hand.md)). SpiderMonkey's two parts took up to 2 hours and 12 minutes, Boa's 3 hours and 29 minutes. Then, with the logs of all parts:

```sh
python3 docs/design/boa-swap/measure/wpt_both_builds.py --sm sm-*.log.gz --boa boa-*.log.gz \
    --every-directory --least 95 --causes 45
```

It prints the shares, the crashes, and the causes that the messages name. The causes in the browser's output and in the tests' sources were looked up beside it.
