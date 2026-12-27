<!-- Copyright (c) Preck.Dev

     This Source Code Form is subject to the terms of the Mozilla Public
     License, v. 2.0. If a copy of the MPL was not distributed with this
     file, You can obtain one at https://mozilla.org/MPL/2.0/. -->

# The lockdown's refused reads at a crash, and four results that were not explained

- **Date:** 19 December 2026
- **Issue:** [#456](https://github.com/Preckster/project-sisu/issues/456)
- **Builds on:** [the web platform tests with the Linux lockdown](README.md) (#357), follow-ups 2, 3, 7 and 8 there; [the test lockdown](../../../process-lockdown-linux.md) (#92, #94)

#357 left four things open: 5,691 refused reads in 52 tests with only "11 or 12 panics" to explain them, two tests that crashed only with `--sandbox`, one that timed out only with it, and one that crashed every time with it. Each has a cause now, one of them as a reading. **None is the lockdown's doing**, and the one change to the lockdown is to its log.

## In short

- **Every refused read is servoshell's panic hook naming the frames of a backtrace.** The hook prints one backtrace, and its last log line makes the constellation's logger take a second. The `backtrace` crate opens the file of each frame's code and does not remember that it could not: one refusal for each frame. [Below](#who-reads-the-files).
- **There were never only 11 or 12 panics.** `slice_filter.py` kept a panic's line only when it had "panicked at" or "internal error" in it, and servoshell's panic hook writes neither unless the message has it. The 52 tests have 39 to 48 panics in a run, at 19 to 22 places in the source; the old marks find 11 of them. Every test with a refused read has a panic. [Below](#the-panics-that-were-not-counted).
- **The reads stay refused, and each is logged once for a process.** The 52 tests leave 97 lines where they left 4,525. [Below](#what-was-changed).
- **`fontfaceset-worker-fontface-crash.html` is a panic of Servo's, in both modes, by chance:** `assertion failed: !obj.is_null()` in `components/script/dom/promise/promise.rs`, when a worker that has used up its stack makes a `FontFace`. Alone it crashed 14 times of 23 without `--sandbox` and 7 of 23 with it. [Below](#fontfaceset-worker-fontface-crashhtml).
- **`discard_iframe_history_1.html` did not crash; the servoshell it was given did not answer.** The test before it leaves a window whose navigation never ends, and Servo's WebDriver server waits for that navigation before it closes the window. The test that comes next on that servoshell is a `CRASH` after 22 s, whichever it is, with and without `--sandbox`, in one process and in several: it is in all seven complete runs of #86 and #357, and was made here on purpose. **`about-srcdoc.html` reads the same way**, but the test that left its window was not found. [Below](#about-srcdochtml-and-discard_iframe_history_1html).
- **`idbcursor_iterating.any.serviceworker.html` was the slow cursor of #355:** 9.5 to 10.3 s against a limit of 10 s in every variant and both modes at the commit that #357 measured, 1.2 s now. [Below](#idbcursor_iteratinganyserviceworkerhtml).
- **The log keeps what a dying servoshell wrote.** `slice_filter.py` keeps the output of the servoshell of each test that ended `CRASH`, `TIMEOUT` or `ERROR`, and `wpt_lockdown.py --dying` prints it test by test. [Below](#the-log-keeps-what-a-dying-servoshell-wrote).

## What was run

In the team's build machine, a debug build of `dev` at `d2ef4b4e520` (SHA-256 of `servoshell` `ef783d6e89ee44b7336e4c8ffb8324aa94af833c55fe7f1b854ab2dc9d49766b`), which has the changes of #355, #454 and #455 that the build of #357 did not have. Every run is `./mach test-wpt --log-raw ...` with `--binary-arg=--multiprocess`, and for the lockdown `--binary-arg=--sandbox` as well; "alone" is `--processes 1 --repeat 3` (or 20) with the one test. The raw logs were read whole, with the servoshells' output. The figures called "after" are from a build of this change's branch.

## Who reads the files

The 52 tests that had a refused read in #357 ([`sb-1.lockdown.tsv`](sb-1.lockdown.tsv)) were run again, four at a time, with `--sandbox` and with `PRECK_LOCKDOWN_STACKS=1`, which makes the lockdown write the stack of each refused call: 4,525 refusals in 33 tests (30 content processes and 3 worker processes), of the same three files as before (`/proc/self/maps` once for each process, the servoshell file 6 to 277 times, `libc.so.6` 0, 2 or 4 times).

**Each of the 33 tests has a panic in its servoshell's output.** Five of them were run once more and the frames of their 479 refusals named with `llvm-addr2line` on the build:

| Under | Refusals | What it is |
| --- | --- | --- |
| `servoshell::panic_hook::panic_hook` → `servoshell::backtrace::print` | 257 | The hook prints a backtrace when `RUST_BACKTRACE` is set (`ports/servoshell/panic_hook.rs:40`). The test runner sets it. |
| `servoshell::panic_hook::panic_hook` → `log` → `servo_constellation::logging::log_entry` → `Backtrace::new` | 221 | The hook ends with `error!("{}", msg)`. The constellation's logger turns an error that is logged while a thread panics into a panic report with a backtrace of its own (`components/constellation/logging.rs:123`). |
| a stack that is cut short | 1 | no caller in it to name |

Under both, the same code: `backtrace::symbolize::gimli::resolve` → `mapping_for_lib` → `create_mapping` → `mmap` → `File::open`. To name a frame the crate (`backtrace` 0.3.76) maps the file that the frame's code was loaded from. It keeps the maps it has made (`mapping_for_lib`, `src/symbolize/gimli.rs`), but when the open fails there is nothing to keep, so it opens the file again for the next frame: the refusals of the servoshell file are the frames of servoshell in the two backtraces, and those of `libc.so.6` the C library's frames in them. `/proc/self/maps` is read once, when the crate first lists the process's libraries (`native_libraries`). A process with no refusal of `libc.so.6` has a backtrace that never reaches the C library; the font-loading test's is one, and it ends in the JavaScript engine's `DoCallFallback` and a frame of machine code that the engine made.

So the answer to "a panic's backtrace fits, but the logs hold only 11 or 12 panics" is that the backtrace is right and the count was wrong.

### The panics that were not counted

servoshell's panic hook writes `message (thread NAME, at FILE:LINE)`. Rust's own "panicked at" is not in it, and "internal error" only when the message has it (`unreachable!`). `slice_filter.py`, `wpt_digest.py` and `wpt_mode_diff.py` looked for those two. In the rerun of the 52 tests they find 11 panics (8 at `components/layout/flexbox/layout.rs`, 3 at `components/webgl/webgl_thread.rs`: the "11 or 12" of #357); looking for the hook's own form as well, there are:

| Run of the 52 tests | Panics | Places in the source | Tests `CRASH` / `OK` / `PASS` |
| --- | --- | --- | --- |
| with `--sandbox` (and the stacks) | 39 | 19 | 27 / 23 / 2 |
| without `--sandbox` | 48 | 20 | 28 / 23 / 1 |
| with `--sandbox`, after this change | 47 | 22 | 28 / 23 / 1 |

They are unwraps and assertions in `components/script` for the most part (`servoparser/mod.rs` 5, `bindings/error.rs` 3 or 4, `webgl/webglrenderingcontext.rs` 3, the others once or twice), some in crates that Servo uses (`content-security-policy`, `selectors`), and the main thread's "Failed to join on the script thread" after some of them. With and without `--sandbox` they are the same panics; the counts differ from run to run by the ones that follow another (the main thread's, a script thread's `Disconnected`) and by a few tests that panic in one run and not in the next.

**What #357's write-up said with the old count** is marked there: "the lockdown does not change the panics" still holds, on these 52 tests; "the 203 more crashes are not panics" was argued from the count, which cannot carry it; the other reasons given there (the 22 s wait, the media in the tests' source) are untouched.

**The 15 `IndexedDB/*.any.serviceworker.html` tests** had refusals from a worker process in #357 (22 of the servoshell file, 2 of `libc.so.6`) and none in these reruns: no service worker of theirs panicked with `--sandbox`. One panic of that kind was seen, once, in the run without `--sandbox`: `Failed to obtain a proxy map. (thread SW:.../IndexedDB/idbcursor-continuePrimaryKey-exception-order.any.worker.js, at components/script/dom/indexeddb/idbfactory.rs:507)`. It may be what #357's run had in each of the 15; that run's logs no longer exist, so this was not checked.

### What was changed

**The reads are not allowed.** [process-lockdown-linux.md, section 2.7](../../../process-lockdown-linux.md#27-what-a-panic-reads-and-why-a-refusal-is-written-once) has the reasons: the files that the lockdown opens for a process are read by code that Servo does not own and that has no other source; here the reader is servoshell's own panic hook, the panic's message and place are written before the backtrace and need no file, and a process's own map of memory and the whole program file are not "a few files that describe the machine". A locked-down process therefore still prints its backtrace as `<unknown>` lines.

**A refused call is written once for a process.** The handler keeps a number for each line it has written and writes no line twice (`first_time` in `preck/process/src/linux.rs`); with `PRECK_LOCKDOWN_STACKS` it writes every one, as before. The same 52 tests, with `--sandbox`:

| | Before (`d2ef4b4e520`) | After |
| --- | --- | --- |
| Lines "was refused" | 4,525, in 33 tests | 97, in 35 tests |
| For one process | 7 to 282 | 2 or 3 |

(35 and not 33 tests: three tests panicked in that run that had not in the one before, and one the other way.) `cargo test -p preck-process` has the test (`a_call_that_is_refused_again_is_in_the_log_once_for_the_process`: four opens of one path, each an error, one line; four lines with the stacks), and it fails when the check is taken out of the handler. `preck-headless smoke --sandbox` passes 20 of 20.

## The four tests

Each alone, three times, in both modes:

| Test | Without `--sandbox` | With `--sandbox` |
| --- | --- | --- |
| `/html/browsers/origin/inheritance/about-srcdoc.html` | `OK` 3 of 3 (251 to 281 ms) | `OK` 3 of 3 (237 to 251 ms) |
| `/html/browsers/the-window-object/garbage-collection-and-browsing-contexts/discard_iframe_history_1.html` | `OK` 3 of 3 (395 to 414 ms) | `OK` 3 of 3 (351 to 361 ms) |
| `/IndexedDB/idbcursor_iterating.any.serviceworker.html` | `OK` 3 of 3 (1,158 to 1,174 ms) | `OK` 3 of 3 (1,193 to 1,251 ms) |
| `/css/css-font-loading/fontfaceset-worker-fontface-crash.html` | `CRASH` 3 of 3; then 11 of 20 | `CRASH` 1 of 3; then 6 of 20 |

### `fontfaceset-worker-fontface-crash.html`

The content process's output, the same in both modes but for the names of the frames (the lines of the backtrace are shortened here):

```text
Error at blob:http://web-platform.test:8000/...:7:14 too much recursion
assertion failed: !obj.is_null() (thread WW:blob:http://web-platform.test:8000/..., at components/script/dom/promise/promise.rs:269)
   ...
   9: <script::dom::promise::promise::Promise>::create_js_promise        components/script/dom/promise/promise.rs:269
  10: <script::dom::promise::promise::Promise>::new_in_realm             components/script/dom/promise/promise.rs:212
  11: <script::dom::promise::promise::Promise>::new                      components/script/dom/promise/promise.rs:205
  12: <script::dom::css::fontface::FontFace>::new_failed_font_face       components/script/dom/css/fontface.rs:250
  13: <script::dom::css::fontface::FontFace as ...FontFaceMethods>::Constructor   components/script/dom/css/fontface.rs:816
[ERROR servo_constellation::constellation] Pipeline failed in hard-fail mode.  Crashing!
```

**The cause.** The test's worker handles a `message` event by dispatching the same event to itself, so the handler calls itself until the engine reports "too much recursion" (line 7 of the worker's script); the handler catches that and then makes `new FontFace('foo', 'x')`. The source `'x'` does not parse, `FontFace::new_failed_font_face` makes a promise to reject, and `NewPromiseObject` gives no object, which `Promise::create_js_promise` asserts that it does (that the used-up stack is why it gives none is a reading of the line before the panic). The page meanwhile reloads the frame that owns the worker after two animation frames. In the runs that passed and were read (two of the three with `--sandbox`), the servoshell wrote nothing during the test, not even "too much recursion". **That reads as a race: whether the worker gets to the bottom of its stack before the reload ends it is the difference between `PASS` and `CRASH`**, and it goes either way in either mode:

| | Crashed | Time to the `CRASH` |
| --- | --- | --- |
| Without `--sandbox`: 3 runs, then 20 | 3 of 3, 11 of 20 | 2.8 to 2.9 s: the panic is 84 ms after the test's start, and the backtrace's names take the rest |
| With `--sandbox`: 3 runs, then 20 | 1 of 3, 6 of 20 | 88 ms: the names are refused, so the process ends at once |
| #357 | 0 of 1 without, 2 of 2 with | 81 and 88 ms |
| #86, several processes | 1 of 2 | 3.2 s |

"Every time with `--sandbox`" was two runs. The 57 refused reads of the servoshell file that #357 saw before the crash are the two backtraces of this panic.

**Not fixed here.** The assertion is Servo's, in a function that every interface that makes a promise goes through, and it cannot return an error as it is written: making it one is a change to each of its callers. It is recorded as a follow-up. No expectation was added for the test: it passes about half the time.

### `about-srcdoc.html` and `discard_iframe_history_1.html`

Both pass alone, and both passed in the directory runs made here. **Their `CRASH` after 22.0 s with no subtest is the runner's "Browser not responding"**, and it does not belong to them. One was caught in a run of `html/browsers` with the lockdown (the test that it hit there was `the-window-object/document-attribute.window.html`), and then made on purpose, with one runner process and three tests in this order:

| Test | Without `--sandbox` | With `--sandbox` |
| --- | --- | --- |
| `/html/browsers/sandboxing/window-open-blank-from-different-initiator.html` | `TIMEOUT` after 60 s (expected) | `TIMEOUT` after 60 s (expected) |
| `/html/browsers/the-window-object/document-attribute.window.html` | **`CRASH` after 22.0 s** | **`CRASH` after 22.0 s** |
| `/html/browsers/the-window-object/garbage-collection-and-browsing-contexts/discard_iframe_history_1.html` | `OK` (a new servoshell) | `OK` (a new servoshell) |

With the WebDriver server's log (`RUST_LOG=webdriver_server=debug`), from the second test's start, in the run without `--sandbox`:

```text
    +7 ms  GetWindowHandles
    +8 ms  SwitchToWindow(SwitchToWindowParameters { handle: "PainterId: 1, TopLevelBrowsingContext(0,2)" })   the first test's own window
    +8 ms  CloseWindow
   +20 ms  SwitchToWindow(SwitchToWindowParameters { handle: "PainterId: 3, TopLevelBrowsingContext(0,4)" })   a window that the first test opened
   +42 ms  CloseWindow
   +42 ms  waiting for navigation to complete
+22003 ms  (the runner) Browser not responding, setting status to CRASH
```

**The cause.** The first test opens a window and leaves it with a navigation that never ends (its subtest is called "One pending navigation", and Servo's expectation for it is `TIMEOUT`, so the runner keeps the servoshell). Before each test the runner closes the windows that the test before it left. Servo's WebDriver server waits for the navigation of the session's window to end before it runs a command (`wait_for_navigation_to_complete`, `components/webdriver_server/lib.rs:838`, called at line 2772 for every command but five that need no window), for as long as the session's page load timeout, which is 300 s. So `CloseWindow` on the left-over window gets no answer, the runner gives up after 22 s, reports the test that it was about to run as `CRASH`, and starts a new servoshell.

**It is in every complete run, in one process as well.** `window-open-blank-from-different-initiator.html` is `TIMEOUT` after 60 s in all of them, and each has a test of `html/browsers` that is `CRASH` after 22.0 s with no subtest, not the same one from run to run:

| Run | The test that was `CRASH` after 22 s |
| --- | --- |
| #86, one process, run 1 | `the-window-object/Window-document.html` |
| #86, one process, run 2 | `the-window-object/Document-defaultView.html`, `origin/inheritance/document-write.https.window.html` |
| #86, several processes, run 1 | `the-window-object/accessing-other-browsing-contexts/indexed-browsing-contexts-01.html` |
| #86, several processes, run 2 | `the-window-object/close-method.window.html` |
| #357, without `--sandbox`, run 1 | `the-window-object/close-method.window.html` |
| #357, without `--sandbox`, run 2 | `the-window-object/accessing-other-browsing-contexts/indexed-browsing-contexts-03.html` |
| #357, with `--sandbox`, run 1 | `the-window-object/garbage-collection-and-browsing-contexts/discard_iframe_history_1.html`, `origin/inheritance/about-srcdoc.html` (and `browsing-the-web/read-media/pageload-video.html`, a media test of #454) |
| Here, `html/browsers` with `--sandbox`, 8 runners (not finished) | `the-window-object/document-attribute.window.html` |
| Here, `html/browsers` with `--sandbox`, 4 runners | `the-window-object/Document-defaultView.html`, `browsing-the-web/navigating-across-documents/javascript-url-query-fragment-components.html` |

`the-window-object` is the directory after `sandboxing`, so one of its tests is what that servoshell gets next; in the two runs made here the test before it on the same servoshell was `window-open-blank-from-different-initiator.html` both times. `discard_iframe_history_1.html` was that next test in #357's run with `--sandbox`; in the other runs another test was. **So it is not a test that fails only with `--sandbox`**: seven different tests of `the-window-object` took that turn in these nine runs.

**`about-srcdoc.html` is a reading.** It is in `origin/inheritance`, which comes before `sandboxing`, so the window it met was left by another test, and which one was not found. That it is the same thing rests on this: the same 22.0 s with no subtest; a pass in every other run, alone and in its directory (run here with the lockdown: 18 `OK`, 7 `TIMEOUT`, `about-srcdoc.html` `OK` after 412 ms); a second test of the same directory hit once in one process (`document-write.https.window.html`); and, in the last run of the table, a third place where it happens, where the test before on the same servoshell had passed (`javascript-url-no-beforeunload.window.html`, `OK` after 582 ms), so a test need not time out to leave such a window. That run had no WebDriver log, so the command that got no answer there was not seen.

**Not fixed here, but since then.** Both halves are Servo's: the wait before `CloseWindow`, and a runner that keeps a servoshell after a test that leaves a navigation pending. The first is mended since [#1955](https://github.com/preck-dev/project-sisu/issues/1955): `CloseWindow` does not wait for the page of the window it closes. The smoke test checks it (*webdriver: a window closes while its page is still loading*).

### `idbcursor_iterating.any.serviceworker.html`

Not the lockdown and not the service worker. At the commit that #357 measured, every variant of the test took the whole of its 10 s limit in several processes, in both modes, and passed or timed out by a few hundred milliseconds:

| Run (several processes) | `.any.html` | `.any.worker.html` | `.any.sharedworker.html` | `.any.serviceworker.html` |
| --- | --- | --- | --- | --- |
| #86, run 1 | `OK` 9,959 ms | `OK` 9,961 | `TIMEOUT` | `OK` 9,964 |
| #86, run 2 | `OK` 10,091 | `TIMEOUT` | `TIMEOUT` | `TIMEOUT` |
| #357, without `--sandbox`, run 1 | `TIMEOUT` | `TIMEOUT` | `TIMEOUT` | `OK` 9,733 |
| #357, without `--sandbox`, run 2 | `OK` 10,158 | `OK` 10,100 | `TIMEOUT` | `OK` 9,884 |
| #357, with `--sandbox`, run 1 | `OK` 9,475 | `TIMEOUT` | `OK` 9,766 | `TIMEOUT` |

(In one process it took 1.8 to 2.6 s.) This is the cursor of [#355](https://github.com/Preckster/project-sisu/issues/355): each step asked the storage thread for the whole range of records. #417 changed that, after #357's commit, and the test now takes 1.2 s alone in both modes (table above). It timed out without `--sandbox` in #86's second run too.

## The log keeps what a dying servoshell wrote

`slice_filter.py` cut a servoshell's output down to the lockdown's lines and the lines with a panic's words, so the lines around a crash were gone, and most panics with them. Now:

- **`slice_filter.py`** keeps a line of servoshell's panic hook whatever its message, and for every test that ended `CRASH`, `TIMEOUT`, `ERROR` or `INTERNAL-ERROR` it keeps what the test's servoshell (its content processes write to the same stream) wrote since the test before it on that servoshell ended, and what it still writes in the five seconds after: at most the first 400 and the last 100 lines, with a line that says how many were left out. A test's end now carries the number of its servoshell (the runner's `browser_pid`), which is how a line is given to a test without guessing from the threads.
- **`wpt_lockdown.py --dying FILE`** prints that output test by test, in the order of the lines' times, with the milliseconds since the test's start. It no longer lists panics as "other preck-lockdown line".
- **`wpt_digest.py`** and **`wpt_mode_diff.py`** count the panic hook's lines as panics.
- **`test_log_tools.py`** makes a small raw log and holds the tools to this (7 tests; each of seven changes that undo a part makes at least one fail).

The run of the 52 tests after the change, 4.3 MB of raw log, is 625 KB cut down, and `--dying` gives 28 tests. One of them, with its first lines and most of the backtrace left out:

```text
== /uievents/mouse/mouseevent-constructor-button-range.html: CRASH after 196 ms (servoshell 840040); 33 lines
       +125 ms  preck-lockdown: content process 840386: open, socket and exec are refused with EPERM and logged ...
       +182 ms  attempt to add with overflow (thread Script#4, at components/script/dom/event/mouseevent.rs:227)
       +182 ms  preck-lockdown: content process 840386: openat("/proc/self/maps") was refused (EPERM)
       +182 ms  preck-lockdown: content process 840386: openat(".../target/debug/servoshell") was refused (EPERM)
       +182 ms     0: <unknown>
       ...
       +184 ms  [2026-12-19T15:18:45Z ERROR servoshell::panic_hook] attempt to add with overflow
       +184 ms  [2026-12-19T15:18:45Z ERROR servo_constellation::constellation] Pipeline failed in hard-fail mode.  Crashing!
```

The digests of #357 were made with the old tools and are left as they are: the logs they were cut from are gone, so their panic counts cannot be made again.

## Seen on the way

- **`html/browsers` with `--sandbox` and eight runner processes went over the build slot's 9 GB** after 328 s and 773 of its tests, while six runners were in `the-window-object` and `windows`, three of them in `open-close` (tests that open windows). It is in the slice that #357 could not finish in its second run (`d07`). With four runner processes the directory finished in 883 s. What holds the memory was not looked at.
- **The runner reports the 22 s `CRASH` against the test that it was about to run**: it cannot know that the servoshell stopped answering because of the test before.

## Follow-ups

1. **`Promise::create_js_promise` asserts that the engine made a promise** (`components/script/dom/promise/promise.rs:269`). After "too much recursion" it does not, and the content process panics: `fontfaceset-worker-fontface-crash.html`, about half its runs. Servo's code; the fix is a promise constructor that can fail, and its callers.
2. **The runner keeps a servoshell after a test that leaves a window with a pending navigation.** Such a test cost the next one a `CRASH` after 22 s, one or two tests of `html/browsers` in every run of the suite, because the WebDriver server waited up to 300 s for the navigation before `CloseWindow`. The server does not wait there any more ([#1955](https://github.com/preck-dev/project-sisu/issues/1955)); a runner that starts a new servoshell after such a test is still open. Reproduction, on a build from before #1955: the three tests above with `--processes 1`. Which test leaves a window for the tests of `html/browsers/origin/inheritance` is still to find, and whether `javascript-url-no-beforeunload.window.html` does it every time.
3. **A backtrace with names in a locked-down process**, without a file: the first process has the same program and could name the frames from their offsets. Until then a panic that happens only with `--sandbox` has its message and place, and no stack.
4. **`Failed to obtain a proxy map`** (`components/script/dom/indexeddb/idbfactory.rs:507`) in a service worker, seen once.
5. **The other panics of the 52 tests** (19 to 22 places, table above) are crashes of a page's content process on input from a test. They are Servo's, and `wpt_mode_diff.py` lists them (its section 6) from logs made with the new `slice_filter.py`.
6. **The memory of `html/browsers` with `--sandbox`** and eight runner processes (above).

## How to repeat it

From the root of a checkout, after `./mach build`:

```sh
M=docs/design/process-split/wpt-multiprocess
SB='--binary-arg=--multiprocess --binary-arg=--sandbox'

# one of the four tests alone, with everything its servoshell wrote
./mach test-wpt --processes 1 --repeat 20 --log-raw font.raw $SB /css/css-font-loading/fontfaceset-worker-fontface-crash.html
python3 $M/slice_filter.py font.raw > font.log
python3 $M/wpt_lockdown.py --dying font.dying font.log

# the test after a test that leaves a window behind (leave out --binary-arg=--sandbox for the other mode)
RUST_LOG=webdriver_server=debug ./mach test-wpt --processes 1 --log-raw after.raw $SB \
    /html/browsers/sandboxing/window-open-blank-from-different-initiator.html \
    /html/browsers/the-window-object/document-attribute.window.html \
    /html/browsers/the-window-object/garbage-collection-and-browsing-contexts/discard_iframe_history_1.html

# who asks for a refused file: the stack of each refusal, then the names of its frames
PRECK_LOCKDOWN_STACKS=1 ./mach test-wpt --processes 1 --log-raw stacks.raw $SB /uievents/mouse/mouseevent-constructor-button-range.html
grep -o 'servoshell(+0x[0-9a-f]*)' stacks.raw | sort -u | sed 's/.*+//; s/)//' | llvm-addr2line -a -f -C -i -e target/debug/servoshell

# the tools' own test, and the lockdown's
python3 $M/test_log_tools.py
cargo test -p preck-process
```

No file of Servo's is changed.
