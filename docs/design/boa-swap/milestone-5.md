<!-- Copyright (c) Preck.Dev

     This Source Code Form is subject to the terms of the Mozilla Public
     License, v. 2.0. If a copy of the MPL was not distributed with this
     file, You can obtain one at https://mozilla.org/MPL/2.0/. -->

# Milestone 5: scripts run, broken into issues

- **Status:** proposed; it becomes the breakdown when its pull request is merged
- **Date:** 22 December 2026
- **Issue:** [#598](https://github.com/Preckster/project-sisu/issues/598)
- **Builds on:** [the plan](../boa-swap.md), section 5 ("Milestone 5"); [milestone 4's check](milestone-4-check.md) (#448); [the glue of the real interfaces](milestone-4-glue.md) (#447); [the reference tests on Boa](reftests-on-boa.md) (#445); [the global interfaces](global-interfaces.md); [the callbacks](script-bindings-callbacks.md), "`function-realm`"

**What was looked at.** `dev` at `0f83a2a4` (the merge of #578), and two throw-away runs of the Boa build in the team's build container (section 3). Source paths without a link are in this repository. The sizes of the issues are a judgement.

## In brief

| Question | Answer |
| --- | --- |
| What is the milestone, in issues? | **Sixteen**, in section 6. |
| How far is the first page that runs its own script? | **One small issue.** A throw-away change of about 70 lines made a page show "The script ran: 6 x 7 = 42" on Boa. |
| What stops the web platform tests? | `window`, `self`, `location` and the other members of `Window` that another origin may reach are not written for Boa at all. Without them the test runner fails before a test starts. |
| What can start at once after the first issue? | Issues 2, 3, 5, 6, 7, 8, 12 and 15. Issues 9 and 10 need nothing. |
| Do the 54 reference tests with a frame of another script thread come first? | **Yes, as an issue of their own (9),** with no dependency. |
| Does Boa have to change? | **One line:** `get_function_realm` made public (issue 10). |
| Does the plan hold? | In outline. Section 4 has the five places where it does not. |

## 1. What exists

| What | Where |
| --- | --- |
| A runtime for each script thread, a job queue, microtask checkpoints, promises and the tracking of rejections | Milestone 4, issues 4 and 8 |
| A realm and a global for a window, with every interface object; one wrapper for each DOM object in a page | Milestone 4, issue 5 |
| A `WindowProxy` as a plain object with no traps, the `this` of a window's realm | Milestone 4, issue 6; [known limits](global-interfaces.md) |
| Generated glue that runs: getters, setters, operations, events, collections | [`milestone-4-glue.md`](milestone-4-glue.md) |
| Evaluating a string in a realm (`js::rust::evaluate_script`), without file name or line | `preck/js/src/boa/rust.rs` |
| Callbacks, event listeners, `queueMicrotask`, reporting of a pending exception | Milestones 3 and 4 |

## 2. What is missing

### 2.1 The stubs marked `5`

`stub_count.py --scripting` gives 24 stubs, 10 of them marked `5`. Each belongs to one issue.

| Stub | File (below `components/script/`) | Issue |
| --- | --- | ---: |
| creating a classic script | `scripting/script_execution.rs` | 1 |
| running a classic script | `scripting/script_execution.rs` | 1 |
| evaluating script on a global | `dom/globalscope/globalscope.rs` | 1 |
| the running script, for a timer's fetch options | `scripting/fetching_options.rs` | 1 |
| compiling a classic script off the script thread | `dom/html/scripting/htmlscriptelement.rs` | 1 |
| executing a script for WebDriver | `event_loop/webdriver_handlers.rs` | 1 |
| compiling an event handler attribute | `dom/event/eventtarget.rs` | 5 |
| the stack of calls for a message of the console | `dom/console.rs` | 6 |
| the content security policy's check of `eval` | `boa/runtime/script_runtime.rs` | 7 |
| the string of a `TrustedScript` given to `eval` | `boa/runtime/script_runtime.rs` | 7 |

### 2.2 What no stub marks

- **The members of `Window` that another origin may reach.** `attribute_issue` and `method_issue` in `codegen/boa.py` leave out every `[CrossOriginReadable]`, `[CrossOriginWritable]` and `[CrossOriginCallable]` member until 6e: `window`, `self`, `frames`, `top`, `parent`, `opener`, `length`, `closed`, `close`, `focus`, `blur`, `location` and `postMessage`. `Location` has no member at all.
- **Named access.** `<div id="log">` is not `log` or `window.log` (`window_named_properties.rs` is a `6e` stub).
- **File names and lines.** `evaluate_script` ignores its compile options, so every error says line 0 of no file.
- **The content security policy.** Nothing connects the two `eval` stubs to Boa, so a page's policy does not stop `eval` on this build.
- **The realm of a function** (`function-realm`): a callback from a frame is reported to the caller's window.
- **A `this` that is the plain `WindowProxy`** where Rust asks for its global panics (`global_scope_from_global`).
- **A Boa build on Windows.** None is made.

## 3. What a throw-away build showed

To order the issues by what stops pages, the stubs of issue 1 were replaced by short bodies that evaluate the source, the stubs of event handlers and of the worker's interrupt did nothing, and, in the second run, `window`, `self`, `top`, `parent`, `frames` and `location` were defined by a line of JavaScript. **None of this is in the tree, and it is not how the issues should write it.** A debug build of `./mach build --features boa` with that change shows "The script ran: 6 x 7 = 42", and `./mach test-wpt --processes 4` runs through WebDriver.

**Run 1, without `window`.** The runner's own first script fails with "window is not defined": 355 tests of the four directories of run 2 end in `ERROR` for that reason.

**Run 2, with the six names.** Counts are of the tests and subtests that this build reported. A test that crashes reports no subtests, and there is no SpiderMonkey run of the same commit beside it, so **these are not the figures of the milestone's check**.

| Directory | Tests | `OK` or `PASS` | `CRASH` | `TIMEOUT` | `ERROR` or `FAIL` | Subtests passed of reported |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| `console/` | 19 | 6 | 8 | 0 | 5 | 47 of 50 |
| `dom/events/` | 218 | 102 | 40 | 48 | 28 | 490 of 625 |
| `dom/nodes/` | 473 | 389 | 57 | 12 | 15 | 9,629 of 10,908 |
| `html/webappapis/timers/` | 27 | 14 | 10 | 3 | 0 | 18 of 24 |
| `html/dom/` | 399 | 251 | 22 | 25 | 101 | 59,454 of 65,128 |

What stops tests, from the panics and messages (a panic is counted each time it is printed, not once for each test):

| Cause | Seen | Issue |
| --- | --- | ---: |
| "Not connected?" in Stylo's query by id: most likely the cast of [#540](https://github.com/Preckster/project-sisu/issues/540) | 72 panics | #540 |
| The `type_id` panic of #540 (slots) | 10 panics | #540 |
| A structured clone is written (`6d`), 27 of them in workers | 29 panics | 8 |
| A module script is created (`6c`) | 8 panics | 8 |
| A `WindowProxy` for another script thread (`6e`) | 4 panics | 9 |
| `global_scope_from_global` of the plain `WindowProxy` | 4 panics | 2 |
| "`NAME` is not defined"; the names read mostly like the ids of elements | 115 script errors | 11 |
| "not a callable function" | 833 subtests, 817 of them in the three `dom/nodes/processing-instruction-attributes*.html` files | None for the 817, which look like one cause: Servo's `ProcessingInstruction` has no attribute methods (`setAttribute` and the rest), and the committed expectations list such subtests as failing on SpiderMonkey's build. The other 16: 13 (not looked into) |
| A reflected attribute reads `undefined` (`marquee.scrollDelay`, `ol.start`, `th.scope`) | about 1,600 subtests of `html/dom/` | 13 (perhaps SpiderMonkey's build fails them too) |

## 4. Where the plan does not hold as written

1. **"Crashes on none" meets stubs of later milestones.** Now that script runs, a page can reach a `6c`, `6d`, `6e` or `7` stub and end the process. Issue 8 makes each such stub throw.
2. **Workers.** `dom/`, `console/` and the timers hold `.worker` variants. Workers are milestone 7's and their messages 6d's, so those variants are **left out of milestone 5's 90 %** and counted apart. They must still not crash.
3. **`window` and `self` are not on the milestone's work list.** Milestone 4's check added them to the check; they need a `WindowProxy` that forwards, which the plan gives to 6e. Issue 2 brings forward the same-origin half (D3).
4. **`function-realm` is needed here,** not later: a same-origin frame is a second realm.
5. **The check's percentage needs a baseline by subtest.** The committed baseline is of `e61b8e4` and by top directory. The check runs both builds of one commit and compares subtests by name, for each of the four directories.

## 5. Decisions

**D1. A script is compiled once and run from what was compiled.** The stand-in gets `compile_script(cx, source, file name, first line) -> CompiledScript` (a `boa_engine::Script`, or the parse error) and `execute_script(cx, &CompiledScript, rval)`. `ClassicScript` keeps it. A parse error is kept as the script's "error to rethrow", as the HTML Standard says.

**D2. The first line is made by newlines in front of the source.** No change to Boa. The column of an inline script's first line is off; that is accepted.

**D3. Until 6e, the `WindowProxy` is an object of the stand-in that forwards to the global of the current `Window`, for the same origin only.** It is built on Boa's proxy with the proxy's target an empty object, so that navigation can change where it forwards. It is the realm's `this` and `globalThis`, and what `window`, `self`, `contentWindow` and an event's `target` give. For a `Window` that the running script may not reach, every operation throws a `SecurityError`; the list of members that another origin may reach stays 6e's. Known difference: `Object.getOwnPropertyDescriptor(window, "document")` says `configurable: true` (ended by issue #1582: the proxy copies such an accessor to its target and reports `false`). **This is not tried.** If Boa's invariants refuse it, issue 2 stops and reports, and the change to Boa for internal methods (`host-objects`, the first step of 6e) comes forward.

**D4. Named access is a proxy on the prototype chain,** between `Window.prototype` and `EventTarget.prototype`, as WebIDL's named properties object is. It needs no change to Boa. (Since issue #2030 it is a host object of our fork and no `Proxy`, so that a circle of prototypes through it is refused.)

**D5. A frame of another script thread gets an empty object as its `WindowProxy`** until 6e: nothing can be read from it. It comes first and alone (issue 9): it needs no script, and the 54 tests with it are part of the milestone's check.

**D6. A stub that script can reach throws a `NotSupportedError` that names the milestone;** it still counts in `stub_count.py`. A stub that no script can reach stays a panic.

**D7. CI runs `console/`, `html/webappapis/timers/`, `dom/events/` and `dom/nodes/` on Boa, as a ratchet.** A file in the tree lists the tests and subtests that fail; the step fails on a new failure, a new crash, and on a listed line that passes. It does not use `tests/wpt/meta`, which describes SpiderMonkey. It is a step of the existing part "servoshell on Boa", which has the build. **Cost:** run 2 took 15.5 minutes for the four directories (container, debug, 4 processes), with 115 crashes and 63 timeouts in it. That part is already the longest of the Linux workflow, which [`checks.md`](../../checks.md) gives as 18 to 22 minutes: it took **15 to 21 minutes** in its last seven successful runs (22 December 2026). So **expect 31 to 37 minutes** until the crashes and timeouts are gone, and expect issue 4 to need the fallback: it measures the part on the runner, and if it takes more than 30 minutes, `dom/nodes/` runs on pushes to `dev` only. If it is still over, the part is split in two. `html/dom/` (8.5 minutes more) is run by issue 13 and the check, not by CI.

**D8. Workers are not ported.** A `.worker` test may fail; it may not crash (D6).

**D9. Windows starts with issue 12, right after the first issue,** so that what Boa breaks there is found while it is small. A part of the Windows workflow builds `servoshell` on Boa and renders the page with its script. Until it is merged, an issue's check on Windows is none.

**D10. Milestone 5 and #561 (Boa's speed) stay apart like this.**

| Both may touch | Milestone 5 | #561 |
| --- | --- | --- |
| `preck/js/src/boa/rust.rs`, the compile and run entry | makes it (issue 1) | puts kept compiled code and parsing on other threads **behind `compile_script`** |
| `scripting/script_execution.rs`, `ClassicScript` | keeps the `CompiledScript` | no new field without telling issue 1's owner while it is open |
| `dom/html/scripting/htmlscriptelement.rs` | compiles on the script thread when `dom_script_asynch` is set | owns real compiling off the thread |
| The fork | `object/operations.rs` only (issue 10) | the lexer, parser, compiler and scope analysis |
| `preck/js-measure` and the benchmark of the heavy sites | does not change them | owns them |

Milestone 5 keeps no compiled code between visits. A cache that #561 adds sits after the integrity and policy checks of the fetch, and keys on the text before D2's newlines.

## 6. The issues

Every pull request says how to repeat what it ran, changes nothing under SpiderMonkey, gives the stub count before and after, gives the lines added and removed in Servo's own files, and adds no stub marked `5`. Issues 1, 9 and 10 are filed as #614, #615 and #616; the others are filed when this page is merged. The numbers 1 to 16 are this page's own. Sizes, of the pull request's own lines: **S** under 300, **M** 300 to 900, **L** 900 to 2,000.

### Issue 1: Classic scripts compile and run: the first page with its own script ([#614](https://github.com/Preckster/project-sisu/issues/614))

- [ ] D1 and D2. Inline and external classic scripts run, and errors are reported to the global with the file name and line.
- [ ] The six stubs of section 2.1 marked 1 are gone. `setTimeout` with a string runs. The running script's fetch options are kept for a timer.
- [ ] The build-check page **with** its script shows "The script ran: 6 x 7 = 42" on Boa, in the Boa part of the Linux workflow, in a content process under the ban on new machine code too.
- [ ] Tests under `gc-stress`, ending with no live DOM object.

**Depends on:** nothing. **Size:** M. **Windows:** none.

### Issue 2: `window`, `self`, `this` and the other members of `Window` that another origin may reach

- [ ] D3, in `preck/js/src/boa/dom/window_proxy.rs`. The generator writes the members of section 2.2 (without `location`, issue 3) for the same origin. `postMessage` writes through the clone stub of issue 8.
- [ ] `window === self && self === globalThis && this === window` at the top level; `event.target === window`; `window.x = 1; x === 1`; a member called on `window` finds its `Window`.
- [ ] A same-origin frame's `contentWindow` and `parent` work and keep their identity across a navigation. A frame of another origin in the same thread gets a `SecurityError` for every read and write: a test tries the global, `document`, a variable and a function.
- [ ] The pull request is marked for a second review: it is the boundary between origins.

**Depends on:** 1. **Size:** L. **Windows:** issue 12's part passes.

### Issue 3: `Location` for the same origin

- [ ] `window.location`, `document.location` and their members work on Boa; assigning `location.href` navigates.
- [ ] A `Location` of another origin in the same thread throws `SecurityError`, with a test.

**Depends on:** 1; merges after 2 (both change `codegen/boa.py`). **Size:** M. **Windows:** issue 12's part passes.

### Issue 4: Web platform tests run on Boa, through WebDriver, in CI

- [ ] `./mach test-wpt` runs against the Boa build and reports.
- [ ] D7: the list, the script that compares a log with it (with a `--self-test`), the step, and its row in `docs/checks.md` with the measured minutes.

**Depends on:** 2, 3. No smaller stand-in for the runner is made to get figures sooner: `testharness.js` itself needs `self`, and a short stand-in for `window` and `self` (run 2's line of JavaScript) has no check of origins and gives objects that are not the `WindowProxy`, so a list of failures made with it would have to be made again. **Size:** M. **Windows:** none (the tests run on Linux).

### Issue 5: Event handler attributes

- [ ] `onclick="..."`, `<body onload>` and `element.onclick` read back work, with the scope of the element, its form and the document, and the five arguments of `window.onerror`.
- [ ] A body that tries to close the function early (`}`) is a `SyntaxError` and runs nothing: the body is parsed alone first.

**Depends on:** 1. **Size:** M. **Windows:** issue 12's part passes.

### Issue 6: Errors reach the page with their place

- [ ] `ErrorEvent`'s `filename`, `lineno`, `colno` and `error`, muted errors of another origin, `unhandledrejection`, and `console.trace()`'s stack (the stub of `console.rs`).

**Depends on:** 1. **Size:** M. **Windows:** issue 12's part passes.

### Issue 7: The content security policy and Trusted Types on `eval`

- [ ] Boa's `HostHooks::ensure_can_compile_strings` asks the policy of the realm's global; `eval` and `Function` are refused and reported where SpiderMonkey's build refuses them. The two stubs of `script_runtime.rs` are gone.
- [ ] `content-security-policy/script-src/` and `trusted-types/` on both builds, differences listed.

**Depends on:** 1. **Size:** M. **Windows:** issue 12's part passes.

### Issue 8: A stub that script can reach throws

- [ ] D6 for the stubs marked `6c`, `6d`, `6e` and `7` that a page reaches: module scripts, structured cloning (`postMessage`, `history.pushState`, IndexedDB), `importScripts` and the start of a worker.
- [ ] One page tries each and goes on running. `.worker` tests of `console/` and the timers fail and do not crash.

**Depends on:** 1. **Size:** S. **Windows:** issue 12's part passes.

### Issue 9: A frame of another script thread gets a `WindowProxy` ([#615](https://github.com/Preckster/project-sisu/issues/615))

- [ ] D5. The 54 tests of [`reftests-on-boa.md`](reftests-on-boa.md), section 3.1, give what SpiderMonkey gives.
- [ ] A script of the outer page (once issue 1 is in) reads nothing from such a frame.

**Depends on:** nothing. **Size:** S. **Windows:** none until issue 12.

### Issue 10: The realm of a function ([#616](https://github.com/Preckster/project-sisu/issues/616))

- [ ] A pull request in `Preckster/boa` (topic `function-realm`) that makes `get_function_realm` public; then the pin, and `realm_of` in the stand-in uses it.
- [ ] The `#[ignore]`d test of [`script-bindings-callbacks.md`](script-bindings-callbacks.md) runs and the one that asserts today's answer is removed.

**Depends on:** nothing. **Size:** S. **Windows:** none until issue 12.

### Issue 11: Named access on `window`

- [ ] D4: elements by `id` and `name`, and frames by name. The order of precedence is WebIDL's and HTML's. The `6e` stub of `window_named_properties.rs` is gone.
- [ ] The document's named properties (`document.formName`) are checked and fixed if they fail.

**Depends on:** 2. **Size:** M. **Windows:** issue 12's part passes.

### Issue 12: The Boa build on Windows

- [ ] A part of `build-windows.yml` builds `servoshell` on Boa and renders the build-check page with its script; the pull request gives its minutes and says what it does to the build cache.
- [ ] If the workflow stays under 30 minutes, the required job waits for the part; otherwise it runs on pushes to `dev` only, and the pull request says so.

**Depends on:** 1. **Size:** M. **Windows:** this is it.

### Issue 13: The four directories to 90 %

- [ ] Both builds of one commit run `dom/`, `html/dom/`, `html/webappapis/timers/` and `console/`; the subtests that only SpiderMonkey's build passes are grouped by cause.
- [ ] Causes of up to a sitting are fixed here; each larger one is proposed as a follow-up.

**Depends on:** 4, 5, 6, 8, 11, and #540. **Size:** L, to be split by cause. **Windows:** issue 12's part passes.

### Issue 14: The reference tests on both builds, again

- [ ] Milestone 4's list and the 22 tests with a classic script; [`reftests-on-boa.md`](reftests-on-boa.md) updated with what still differs. For 11 of the 22 the script is Servo's own media controls, in the shadow tree of an `audio` or `video` element (3a there): it takes issue 1's path, and it names neither `window` nor a global `self`.

**Depends on:** 1, 8, 9, and #540. **Size:** S. **Windows:** none.

### Issue 15: Kernels and the collection pause on the build ([#636](https://github.com/Preckster/project-sisu/issues/636))

- [x] The six kernels run in `servoshell` on Boa ([`measure/run_kernels.sh`](measure/run_kernels.sh)), and the pause with a tree of 100,000 and 1,000,000 nodes made by script, beside the recorded figures: [`milestone-5-kernels.md`](milestone-5-kernels.md).

**Depends on:** 1. **Size:** S. **Windows:** none.

### Issue 16: The milestone's check

- [ ] `milestone-5-check.md`: each item of the plan's check with its command and figure, the stub count, wall observation 3 (the share of `dom/`, plan section 8), and what is not met.

**Depends on:** 1 to 15. **Size:** M. **Windows:** says what issue 12's part covers.

## 7. Order

| Wave | Issues | Starts when |
| --- | --- | --- |
| 1 | 1, 9, 10 | now |
| 2 | 2, 3, 5, 6, 7, 8, 12, 15 | 1 is merged |
| 3 | 4, 11, 14 | 4 after 2 and 3; 11 after 2; 14 after 8, 9 and #540 |
| 4 | 13, then 16 | 13 after 4, 5, 6, 8, 11 and #540 |

The critical path is 1, 2, 4, 13, 16. Pairs that edit the same file and merge one after the other: 2 and 3 (`codegen/boa.py`), 2 and 11 (`window.rs`), 5 and 6 (the arguments of `onerror`).

## 8. What can go wrong

| Risk | What would show it, and what then |
| --- | --- |
| D3's proxy cannot be made (Boa's invariants, or glue that does not unwrap it) | Issue 2's tests. Bring `host-objects` forward; the path grows by one L issue. |
| The boundary between origins has a hole while it is half done | Issue 2's tests and second review. The Boa build is not the default and is not shipped. |
| `dom/` is weighted by a few very large files, several of which drive frames (`dom/ranges/`, `dom/traversal/`), and neither was run in section 3 | Issue 13's first run. |
| A debug Boa build is slow enough that tests time out | Issue 4's list shows timeouts. Run CI's tests with a longer timeout, or build optimised. |
| Deep recursion ends the process ([#517](https://github.com/Preckster/project-sisu/issues/517)) | A crash in the four directories. #517 then blocks the check. |
| The collector's pause on large pages (plan, risk R3) | Issue 15's figures: 22.5 ms with 100,000 nodes and 298 ms with 1,000,000 ([`milestone-5-kernels.md`](milestone-5-kernels.md)). Real pages are still to be measured. |

## 9. How to repeat section 3

There is no script for it, because the change is thrown away: replace the bodies of the stubs of section 2.1 by a call of `js::rust::evaluate_script` in the global's realm, then `./mach build --features boa` and `./mach test-wpt --processes 4 --log-raw LOG console html/webappapis/timers dom/events dom/nodes` (and `html/dom`). Issue 4 is the repeatable form.
