<!-- Copyright (c) Preck.Dev

     This Source Code Form is subject to the terms of the Mozilla Public
     License, v. 2.0. If a copy of the MPL was not distributed with this
     file, You can obtain one at https://mozilla.org/MPL/2.0/. -->

# What runs on every pull request, and what does not

**On every pull request** that changes more than documents ([Documents only](../checks.md#documents-only)) and is not a draft ([Drafts](drafts.md#drafts)) (and every push to `dev` or `main`), in the six checks:

| What | Where | Why it is on every pull request |
| --- | --- | --- |
| Debug build of servoshell, with `crown`, `--locked` and warnings as errors | Linux and Windows | A change that does not compile, or that adds a warning, or changes `Cargo.lock` without saying so, is the commonest breakage and must never reach `dev`. Windows is the first target, so it is not left to a later job. |
| Servo's smoke test (`./mach smoketest`) | Linux and Windows | It shows that the program that was built starts and exits. About 2 to 5 seconds. |
| Headless smoke test (`preck-headless smoke`, then again with `--single-process`; on Linux also with `--sandbox`) | Linux and Windows | [Below](#headless-smoke-test-why-on-every-pull-request). |
| Media probe (`etc/ci/check-media-probe.ps1`: `preck-headless load docs/media-probe/media-probe.html`, compared with the expected file) | Windows | The programs were built without GStreamer: `canPlayType` answers `""` for sixteen types and the other interfaces are as they were (issue #269). It runs again on the collected copy of the download. Seconds. |
| The browser window's tree read through UI Automation (`preck-shell.exe` started, then `uia-dump check-tree preck/shell/uia-expected-tree.txt`, and, since issue #117, `uia-dump expect-focused` after each move of the keyboard, and, since issue #118, `set-value`, `select-text`, `expect-value`, `expect-caret` and `expect-selection` on the address field) | Windows | A control that loses its name or its type, a tree that names the wrong control as having the keyboard, or an address field whose text, caret or selection a screen reader cannot read or change, makes a screen reader's view of the window unusable and changes nothing that can be seen, so no other check would notice. The check reads the window through the interface a screen reader uses, since nobody can listen to one here. It adds about 20 seconds. |
| Unit tests (`./mach test-unit`, 1,117 tests in 66 programs, and the `cargo test` commands of the tables under [Tests of each crate](../checks.md#tests-of-each-crate) that are not about the JavaScript engine) | Linux and Windows | They are the project's own safety net. After the build they cost 5 to 11 minutes, which is the price of compiling the tests; running them takes under a minute. |
| JavaScript engine tests (`preck-js-check` and `preck-dom-check`, once with SpiderMonkey and once with Boa) | Linux | They are the test of the plan's central claim, that code written against SpiderMonkey's names means the same on Boa. Seconds to run; the cost is compiling Boa, Wasmtime and the tests. The test that must not compile (`preck/dom-check/tests/compile_fail.rs`) asks Cargo where the built crates are with the packages and features of these two commands, so that it builds nothing; with other arguments the SpiderMonkey build of `mozjs`'s glue ran again inside the test, which took 620 s instead of under a second.
| Script tests (`./mach test-scripts`) | Linux | They test `mach`'s Python code, which is the same on both systems. |
| Clippy, warnings as errors, also over our crates' tests | Linux | Rust's lints catch mistakes the compiler does not, at a cost of about 8 minutes. The crates under `preck/` are linted a second time, with their tests, for about 3 minutes more. |
| servoshell on Boa (`cargo check --locked -p servoshell --no-default-features --features boa,default_engine,media-gstreamer`, in the Clippy job) | Linux | The Boa build of `servoshell` is type-checked and borrow-checked, with every web feature of a real build: a change on SpiderMonkey that breaks a file on Boa fails the pull request that makes it. |
| `./mach build --features boa --locked` (the part `servoshell on Boa` of the Linux workflow) | Linux | [Below](#the-boa-build-why-on-every-pull-request). |

### The Boa build: why on every pull request

The Boa build of `servoshell` is made, debug, from nothing, on a runner of its own (since issue #477;
before, the one job deleted the output of the SpiderMonkey build first, because the runner's disk has no room for two builds).
Its compiles (about 1,500) are kept in the part's [own store](../checks.md#the-parts-own-stores-issue-592).
Since issue 15 of milestone 4 ([#444](https://github.com/Preckster/project-sisu/issues/444)) it also runs the program it made, on the build-check page of `docs/building.md` (`docs/design/boa-swap/pictures/build-check.html`;
`check-page.sh` in the same folder), twice: `servoshell --headless --exit --output` in one process, and `servoshell --multiprocess --sandbox --headless --exit --output`, where the page loads in a content process under the test lockdown with new machine code banned (a Boa build has no `js_jit`, which would lift the ban).
Since [#614](https://github.com/Preckster/project-sisu/issues/614) the page's script runs, and a page of classic scripts (`build-check-scripts.html`: inline and external scripts, errors with their file and line, `setTimeout` with a string, and since [#629](https://github.com/preck-dev/project-sisu/issues/629) the column and the error of an `ErrorEvent`, muted errors and rejections, `unhandledrejection` and `rejectionhandled`) is loaded the same two ways.
Each of these PNGs must be the same bytes as that of the page which shows the expected text without a script (`build-check-expected.html`, `build-check-scripts-expected.html`).
Since [#631](https://github.com/Preckster/project-sisu/issues/631) the same is done with `build-check-stubs.html`, which tries every stub that script can reach and must show `build-check-stubs-expected.html`;
it needs an origin, so `check-page.sh` serves it on 127.0.0.1 with `python3 -m http.server`.
Every run of `check-page.sh` has a storage of its own (`--temporary-storage`, since [#1288](https://github.com/preck-dev/project-sisu/issues/1288)): the port can be one that an earlier run had, and with a storage that stays, the database of `build-check-stubs.html` would be there already, no `upgradeneeded` would come and the run would not end.
A run fails if servoshell does not end with status 0 within 120 seconds, if it logs a panic (a stub of the Boa build that is reached panics, decision D3 of the milestone), if it writes no PNG, and the second also fails if no content process logged `preck-lockdown: content process N: ... new machine code is banned` on a line marked `[content N]` with the same number (since [#936](https://github.com/preck-dev/project-sisu/issues/936)), so a content process that did not start, or did not get the lockdown or the ban, fails it.
Both PNGs of the build-check page must also be the same bytes as the one that the SpiderMonkey build made in the step "The build-check pages, rendered on SpiderMonkey (check-page.sh)" of the build part, which also renders the page of classic scripts and its expected page and compares the two (and since [#630](https://github.com/Preckster/project-sisu/issues/630) the pages of `eval` under a content security policy and under Trusted Types, `build-check-eval.html` and `build-check-trusted-eval.html`, which the Boa part loads in both ways too);
the comparison between the builds is a step of whichever of the two parts is later (`etc/ci/compare_build_check.sh`), or of the job `Linux build-check pictures compared` when neither made it ([The required checks](branch-protection.md#the-required-checks)).
Since issue [#540](https://github.com/Preckster/project-sisu/issues/540) it does the same with a second page, `build-check-slots.html` (a `<details>` with content and a shadow tree with a slotted node, which layout reads through the slot), in both ways, and compares with the PNG that SpiderMonkey made of that page.
A check of the part `servoshell on Boa` that fails does not end its step (issue #1169): the pages after it are loaded too, and the step fails at its end with a list of what failed.
When two pictures differ, `check-page.sh` prints the log of `servoshell` of each, and the pictures and logs are uploaded as the artefact `differing-pictures-boa`, kept for 7 days.
The runs add a few seconds to the job (the step prints how many);
the SpiderMonkey renders add a few more.
What the build costs is in the pull request of issue #443.
Since [#633](https://github.com/Preckster/project-sisu/issues/633) Windows has a part of this name too ([Windows build and test](../checks.md#windows-build-and-test), point 6).

### Headless smoke test: why on every pull request

It shows that pages load, run scripts, lay out and render, that failures are reported, and that runs are isolated;
the first run does so with page content in content processes (the default), the second with every page in the servoshell process.
On Linux a third run has the test lockdown on, and shows that pages still render when a content process may not open files (fonts, issue #93), and that none is refused a file, a program or a socket (issue #94), and that every content process logged that it was locked down (the check for refusals alone is green when none was).
With content processes it also shows that the first process does what issue #95 asks of it ([`design/process-broker.md`](../design/process-broker.md)): a page that asks for a `file:` address is refused, the refusal is logged and the page goes on;
a shared worker that asks for one is refused under the name of its manager process, and goes on;
a page that a redirect leads to another site has its cookies and storage;
and no other page was refused anything.
Seconds each.

**Not run on pull requests, and not run anywhere yet.** Each of these needs a decision that is not this job's to make: the rules for the workflows of the checks allow no schedule, no manual run and no other trigger, so "less often" can only mean "on a push to `dev` or `main`", and nothing needs that yet.

| What | Measured cost | Why it is left out |
| --- | --- | --- |
| A release build (`--release`) and its smoke test | Linux: build 14 min 49 s. Windows: build 23 min 44 s. Both passed the smoke test. Measured once each, without the unit tests. | The debug build already compiles the same code and runs the same tests. A release build finds only what differs between the profiles (optimisation-dependent bugs, build-time errors in release-only code), and it would roughly double the wait on Windows. **Proposal:** a job that runs on a push to `main` only, so on each release, which is when it matters; it can be copied from the two jobs above with `--release`, and it needs its own pull request. |
| Web Platform Tests (`./mach test-wpt`), all of them on the build with SpiderMonkey | Not measured. Servo runs them in 20 chunks on its own runners, after a build. | Hours of runner time, a release build, and a test image that Servo builds and stores. Our engine is still Servo's, whose results Servo publishes. Worth doing when our changes affect behaviour. Four directories run on the Boa build ([Web platform tests on Boa](../checks.md#web-platform-tests-on-boa)). |
| Servo's other test commands: `test-devtools`, the C API tests (`servo-capi-tests`), the build of `libservo` with the oldest supported Rust version | Not measured. | Nothing of ours uses them yet. Each can be added as a step when something does. |
| Other platforms: macOS, Linux on ARM, Android, OpenHarmony | Not measured. | Not target platforms yet (the roadmap puts Windows first). |
| Code coverage, benchmarks, and uploads of packages or timings | Not run. | Servo's versions need secrets (the coverage and benchmark services) or artefacts, which the rules forbid. The one artefact we make is the Windows test build, which needs no secret ([The Windows download](../checks.md#the-windows-download)). |
| `./mach package` | Not run. | It builds the installer and is needed for releases only. On Windows it needs WiX, which the runner does not have. |

## Memory and disk

**What we propose if a Windows run fails for lack of memory** (none of this has been tried or measured, and none of it weakens what is built), in this order: fewer compiler jobs for the build and for compiling the tests, with `.\mach build -j 3` and `CARGO_BUILD_JOBS=3` set for `.\mach test-unit` (cargo reads that variable), which is slower and keeps fewer compiler processes in memory at once; then no debugging information at all, `CARGO_PROFILE_DEV_DEBUG=0` instead of `line-tables-only`, which makes the object files and the linker's work smaller. The jobs have not been changed, because [the four passing runs](history/times.md#runner-usage) do not show that either is needed, and each costs minutes on one of the two slowest checks. A failure for lack of memory should be reported in the pull request that finds it, with the run's number, and the fix made in its own pull request.

**Disk.** The Linux and the Windows runner have room left, but not for ever: `target/` will grow as we add crates and as Servo grows. If a job runs out, say so in the pull request that finds it, and propose a fix. The options for disk, none of them tried here and none of them weakening what is built: no debugging information at all (`CARGO_PROFILE_DEV_DEBUG=0`, which makes `target/` smaller); deleting what the runner image carries and we do not need (`/usr/local/lib/android`, `/usr/share/dotnet` and `/opt/ghc` on `ubuntu-24.04`, which Servo's workflows clear with a third-party action that we do not use). Dropping a test or a platform would weaken the checks, and is not on that list.
