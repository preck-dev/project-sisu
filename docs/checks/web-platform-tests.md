<!-- Copyright (c) Preck.Dev

     This Source Code Form is subject to the terms of the Mozilla Public
     License, v. 2.0. If a copy of the MPL was not distributed with this
     file, You can obtain one at https://mozilla.org/MPL/2.0/. -->

# Web platform tests on Boa

Since issue #627 (decision D7 of [milestone 5](../design/boa-swap/milestone-5.md)) the Linux part `servoshell on Boa` runs `console/`, `html/webappapis/timers/`, `dom/events/`, `dom/nodes/` and, since issue #1953, `content-security-policy/wasm-unsafe-eval/` through WebDriver on the `servoshell` that it has just built, with 4 processes, and compares what it gets with the list in [`tests/boa/wpt/failures/`](../../tests/boa/wpt/failures). The list is one file for each of those directories, `failures/<directory>.txt` (`failures/dom/events.txt`, say); a directory of which nothing fails has no file, and a line in the file of another directory is an error. Each line names a test, or a subtest of one, that does not pass on Boa. The step fails on a failure that is not listed, on a crash where no crash is listed, on a listed line that passes or is no longer reported, and on a run that did not end. What a change mends is therefore taken out of the list by the same pull request. `tests/wpt/meta` describes SpiderMonkey and is not asked what to expect; the runner still reads it for the preferences of each directory and for the tests that are switched off.

Boa is the default engine (issue #2209), and these are the expectations that the checks hold. No check runs the web platform tests on SpiderMonkey. What passes there only is in the same lists, by directory: a line of them whose test or subtest `tests/wpt/meta` does not expect to fail.

A test that ends in `CRASH` or `TIMEOUT` has one line, for itself: how many of its subtests it reported before it ended is chance, so they are not compared. A line that begins with `FLAKY` passes with either result (for a test, with all its subtests); those are what did not agree between runs of one build. A debug build on a shared runner is not steady, so when at most 40 tests differ from the list they are run once more: a difference that does not come back is printed as a warning on the run's page and does not fail the step. A crash that comes only now and then passes this way too: read the warnings.

**Run it yourself**, on Linux: `./mach build --features boa`, then `python3 etc/ci/boa_wpt.py run`. To write the list again, give `python3 etc/ci/boa_wpt.py update` the raw logs (`./mach test-wpt --log-raw`) of complete runs of all five directories, or the files of the artefact `boa-wpt-logs` that every run of the part keeps for 7 days; it keeps the `FLAKY` lines that the list has and marks as `FLAKY` what the logs do not agree on. `python3 etc/ci/boa_wpt.py --self-test` tries the comparison, and the step runs it first.

**Minutes.** The first four directories (749 tests) add 7 to 9 minutes to the part, which has a limit of 30, so `dom/nodes/` stays in every run.
