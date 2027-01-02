<!-- Copyright (c) Preck.Dev

     This Source Code Form is subject to the terms of the Mozilla Public
     License, v. 2.0. If a copy of the MPL was not distributed with this
     file, You can obtain one at https://mozilla.org/MPL/2.0/. -->

# The parts of the two build workflows

**Why (issue #477).** `Linux build and test` and `Windows build and test` were one job each and ran every step one after another in one job. The rest was set-up and tests that do not depend on one another. Each workflow now has:

1. **One job for each part**, with a fixed name, so that it can be required: the parts run at the same time, each on a runner of its own, each with the same set-up (checkout, tools, its store of compiled crates, the system packages or the Rust toolchain) and then the steps of its own part. The list of steps is written once, in the job `build` (the YAML anchor `part-steps`), and the other parts run the same list; every other step is skipped by `github.job`, the job's id, in its `if:`. A skipped step costs nothing, so the file keeps the steps in one list, in the alphabetical order of their `cargo test` commands, which `etc/ci/check_checks_doc.py` reads.
2. **No job that adds the parts up.** The rulesets require each part and the first job by name, so GitHub works out the result itself ([The required checks](../branch-protection.md#the-required-checks)). A part that was wanted must have succeeded and every other is skipped.
3. **On a push to `dev` only, a job that deletes older stores** (`Linux stores, older ones deleted`, `Windows ...`; [below](../../checks.md#the-build-cache)).

Each part's steps are a list under its name: **one line for each step, sorted by the name before the colon** (capitals, backticks and dots ignored). The order of the lines says nothing about the order in which the steps run. A new step is a new line in its place; do not join it to another line or count the lines anywhere, so that two pull requests that each add one merge without a conflict.

## `Linux part (build, smoke tests, window)`

- Build: `./mach build --use-crown --features spidermonkey`
- `crown`: installed here, and the build runs with it
- GStreamer: the check that it fetches nothing by itself
- Headless: `preck-headless` and its three smoke runs
- Named access: the page of named access on `window` and `document` on the SpiderMonkey build (`python3 tests/boa/window-proxy/run.py target/debug/servoshell named.html scripts.html dictionaries.html open.html circles.html returning.html third-thread.html wasm-frames.html ports.html module-errors.html`, with the page of a module that waits and then fails, whose failure is reported when it comes and nothing before, issues #1012 and #1243, the page of message ports whose state changes while a message is written, issue #1868, the page of 100 removed frames that each held 50 `WebAssembly` memories, which are all given back, issue #2120, the page of circles of prototypes, issue #2030, the page of a frame that goes to another site and back and is one window, in one process and with content processes, issue #2057, the page of a frame of a third script thread and of what its window is after the frame is removed, issue #2056, and with it the page of scripts whose results come before or after the document waits for them, issue #1866; it also reads members of `document` often enough for them to be cached and then gives an element their name, issue #1147)
- Proxy: the leak test of the proxy
- Smoke test: Servo's smoke test
- SpiderMonkey: the window's unit and page tests on it (issue #2209)
- Tab close: a tab with an endless script is closed (`python3 tests/boa/tab-close/run.py target/debug/servoshell`, issue #855), and before that, in the same run, a tab whose last handlers never end (issue #1391), which also fails unless a tab that opened and then lost a second tab on its own thread still runs script, or if the tab that opened a second one with an endless handler loses its mutation observer's notifications (issue #1243)
- Time zone: the page of `Date` and `Intl` in the system's time zone on the SpiderMonkey build (`python3 tests/boa/time-zone/run.py target/debug/servoshell`, issue #1932)
- Window: the browser window (`-p preck-shell`), for the typing check; its other checks are in the page tests' part (issue #2223)

## `Linux part (unit tests)`

- preck-blocker: its `cargo test`
- preck-broker: its tests, the test programs side by side (`cargo nextest run`, issue #2232)
- preck-fonts-check: its `cargo test`
- preck-headless: its `cargo test`, also with the feature `engine-makes-no-machine-code`
- preck-media: its `cargo test`
- preck-process: its `cargo test`
- preck-shaping-check: its `cargo test`
- preck-shell: its `cargo test`
- preck-wasm-compiler: its `cargo test`
- preck-wasm-requests: its `cargo test`
- Script tests: `./mach test-scripts`
- servo-media-av1 with `media-video-in-page-process`: its `cargo test` (installs NASM if it is missing)
- servo-media-rust with `media-video-in-page-process`: its `cargo test`
- servo-pixels with `media-video-in-page-process`: its `cargo test`
- Unit tests: `./mach test-unit`

## `Linux part (engine tests)`

- Boa: the tests of the JavaScript engines with Boa
- Boa, collecting: the same, collecting at every allocation
- Glue: the tests of generated glue with each engine
- Machine code: the check that no new machine code is mapped
- SpiderMonkey: the tests of the JavaScript engines with SpiderMonkey
- Trial: the trial's checks

## `Linux part (page tests)`

- Page tests: the `cargo test -p preck-shell --test …` page tests that start a server on the loopback address and load pages in the engine
- preck-shell with the window: the `cargo test` of its unit tests with the window
- Search field and check box: the tests of the search field of Settings and of the check box, which need neither a server nor pages in the engine
- WebAssembly in a release (issue #2131): a page of the window has `WebAssembly` in a usual build; the window built with `PRECK_RELEASE_TAG` set, as a release is, has none, also with `--multiprocess`, and has it with `--multiprocess --sandbox` (`python3 tests/boa/wasm-release/run.py target/debug/preck-shell`, after the window's other checks)
- Window: the browser window (`-p preck-shell`) and the checks that run it (issue #2223)
- Window check, downloads: the check of downloads
- Window check, place: the check of the place
- Window check, self-check: the window's self-check
- Window check, start pages: the check of the start pages
- Window check, `strace`: the `strace` checks, typing in the address field (issue #551) among them
- Window check, tabs: the check of tabs

## `Linux part (servoshell on Boa)`

- Blobs: a page on blobs whose slices are still in use (issue #1392)
- Build: `./mach build --features boa`, and the build-check page on that build (issue #443, #444). The build part renders the same page with the SpiderMonkey build; both parts hand their PNGs on as one-day artefacts (`build-check-spidermonkey`, `build-check-boa`), and whichever of the two parts is later compares the bytes, or else the job after both (issue #2428)
- Glue: the tests of the glue of the real interfaces on Boa (issue #447)
- Smoke tests: Servo's, `preck-headless`'s three runs, the leak test of the proxy and the GStreamer check, on the Boa build (issue #2209). Side by side with the three runs: the pages of two origins and the dedicated, shared and service workers (issue #2232)
- Late interfaces: a page on interfaces that are made when a script first names them (`late-interfaces.html`, issue #2679)
- Layout deep in a recursion: layout at the bottom of getter and event recursions, with content processes (`python3 tests/boa/stack/run.py target/debug/servoshell --multiprocess`, issue #1872)
- Message ports: a page of message ports whose state changes while a message is written (`ports.html`, issue #1868)
- Named access: a page of named access on `window` and `document` (issues #632 and #1012)
- Names after `delete`: a page on names read through the window's prototypes after a `delete` (issue #1040)
- Pages of `window-proxy`: each page that `tests/boa/window-proxy/run.py` loads fails unless every line it logs says PASS
- Panics, empty settings stack: script that runs with an empty settings stack (`incumbent.html`, with the preference `dom_testbinding_enabled`), one of three pages on panics that ended a content process (issue #1449); it fails unless every line it logs says PASS
- Panics, leaving: a page that is left while it holds canvases and WebGL objects (`leaving.html`, with `--multiprocess --exit`), one of the three pages of issue #1449; it fails unless every line it logs says PASS
- Panics, rejected promise: a rejected promise (`rejections.html`), one of the three pages of issue #1449; it fails unless every line it logs says PASS
- Prototypes: a page on the prototypes of the window (issue #1011)
- Scripts and the document: a page of scripts whose results come before or after the document waits for them (`scripts.html`, issue #1866)
- Settings objects: a page of the incumbent and entry settings objects (`settings.html`, issue #854, with the preference `dom_testbinding_enabled`)
- Shared workers (`python3 tests/boa/shared-worker/run.py target/debug/servoshell`, issue #1887): two pages share the worker of one name, each through a port of its own; it stays while one of them is open and is gone when the last is closed, also one in an endless loop; after 100 shared workers no thread and no DOM object of theirs is left; a shared worker whose thread panics leaves neither, and the next one starts; a module worker is shared and ends the same way, with its imports (issue #1951), a connection of the other type and a script or import that fails get an `error` event, and one whose import is on its way or loops is gone with its page; the same with `--multiprocess`
- Service workers (`python3 tests/boa/service-worker/run.py target/debug/servoshell`, issue #1957), with their preference on: one is registered, starts and answers a message; unregistered ones, also one in an endless loop and one whose thread panicked, leave no thread and no DOM object; the same with `--multiprocess`
- Store: the part has a [store of compiled crates of its own](../../checks.md#the-parts-own-stores-issue-592)
- Tab close: a tab with an endless script is opened and closed through WebDriver, with one process and with several (`python3 tests/boa/tab-close/run.py target/debug/servoshell`, issue #855, and the same with `--multiprocess`, issue #1822), which fails unless the script ran and the program then stopped using the processor, and unless the same checks of two tabs on one script thread pass as in the build part
- Time zone: `Date` and `Intl` show the system's time zone, by `TZ` without the zone files, by a `TZ` that names no zone and then by the system's setting (`tests/boa/time-zone`, issue #1932)
- Two origins: the pages of two origins and a navigation on the Boa build (`python3 tests/boa/window-proxy/run.py target/debug/servoshell`, issue #625, and `Location` on them, issue #626)
- Web platform tests: the [web platform tests on Boa](../../checks.md#web-platform-tests-on-boa) against the list of what fails (issue #627)
- Cranelift: servoshell on Boa is built without it (`cargo tree`, issue #1990)
- WebAssembly, on by default (issue #1953): a page compiles a module that takes long (`python3 tests/boa/wasm-compile/run.py target/debug/servoshell`, issue #1890, and the same with `--multiprocess` and with `--multiprocess --sandbox`), which fails unless its timer fires meanwhile and each way of compiling ends as it should, or if the program panics when a frame is removed or a tab closed while it compiles; and unless a small module of one tab is compiled while the workers of another compile without end (issue #1990)
- WebAssembly shares: with content processes, the windows that pages open, also over two steps and after the first is closed, compile in the share of the window that the person opened, and that window's other tab has a share of its own and gets its module beside windows that compile without end (`python3 tests/boa/wasm-shares/run.py target/debug/servoshell`, issue #2070)
- WebGL objects: a page that lets go of many WebGL objects (`freed.html`, issue #1671, with one process and with several; `run.py` counts in the log of the WebGL thread what it is told to delete), which fails unless every line it logs says PASS
- Window on Boa: `cargo tree` names no `mozjs` crate for it ([Building with SpiderMonkey](../../building.md#building-with-spidermonkey), issue #1829). The part "page tests" builds and checks that window
- `window.open`: a page of `window.open` and the other members that give a window (`open.html`, issue #1243)
- Workers: dedicated workers (`python3 tests/boa/worker/run.py target/debug/servoshell`, issue #1827): a worker runs what `importScripts` brings; a worker in an endless loop is gone within a second of `terminate()` and of its page being closed; after 1,000 workers no thread of theirs is left, and no worker ends with a DOM object alive; a worker that panics takes down its page and not the program; a module worker runs what it imports, and one in an endless loop is gone within a second of `terminate()`; the same with `--multiprocess`

## `Windows part (build, smoke tests, crates)`

- Build: `.\mach build --use-crown --features spidermonkey`
- `crown`: installed here, and the build runs with it
- Download, for a push to `dev`: the window build, and the collection and trial run of the download, which is handed on to the job `Windows download` ([The Windows download](../../checks.md#the-windows-download))
- Headless: `preck-headless` and its four smoke runs
- Media probe: the media probe
- `OpenProcess`: the `OpenProcess` check
- preck-blocker: its `cargo test`
- preck-broker: its `cargo test`
- preck-process: its `cargo test`
- preck-shaping-check: its `cargo test`
- preck-wasm-compiler: its `cargo test`
- preck-wasm-requests: its `cargo test`
- servo-media-av1 with `media-video-in-page-process`: its `cargo test` (installs NASM if it is missing)
- servo-media-rust with `media-video-in-page-process`: its `cargo test`
- servo-pixels with `media-video-in-page-process`: its `cargo test`
- Smoke test: Servo's smoke test
- SpiderMonkey: the window's unit and page tests on it (issue #2209)

## `Windows part (browser window, UI Automation)`

- preck-shell: its `cargo test`
- preck-uia-check: its `cargo test`
- UI Automation: `uia-dump`
- Window: the browser window (`-p preck-shell`)
- Window check, pages: the page checks
- Window check, pictures: the pictures, and the pictures kept as artefacts
- Window check, self-check: the window's self-check

## `Windows part (unit tests)`

- GStreamer: this is the only part that installs it (the unit tests build the engine's GStreamer back end; the programs are built without it)
- ipc-channel: the tests of the ipc-channel fork
- Unit tests: `.\mach test-unit`

## `Windows part (servoshell on Boa)`

- Build: `.\mach build --media-stack dummy --features boa`
- Build-check pages: the build-check pages on that build (issue #633); their pictures are kept for 14 days as the artefact `build-check-boa-windows-<sha>`
- Smoke tests: Servo's, `preck-headless`'s three runs and the `OpenProcess` check, on the Boa build (issue #2209)
- Time zone: `Date` and `Intl` show the system's time zone, by `TZ`, by a `TZ` that names no zone and then by the system's setting (`tests/boa/time-zone`, issue #1932)
- Try build, for a push to `dev`: the collected folder of the window on Boa is kept for 14 days as `windows-try-build-boa-<sha>`
- WebAssembly shares: the check of the Linux part (`python tests/boa/wasm-shares/run.py target/debug/servoshell.exe`, issue #2070)
- WebAssembly: the page of the Linux part (`tests/boa/wasm-compile`, issues #1890, #1953 and #1990), in one process, with `--multiprocess` and with `--multiprocess --sandbox`
- WebAssembly limits: `cargo test -p preck-js --test wasm_limits` with Boa
- Window on Boa: the browser window on Boa (issue #1829): no `mozjs` crate, the licence pages of its own build and of the compiler of WebAssembly, the build, and a run from the collected folder

The window of the part "browser window" is the default one, on Boa: its checks and page tests are those of the window on Boa (issue #2232). Its page tests under the lockdown are also under the ban on new machine code (issue #1870).

## What holds for all parts

**What each part pays again, and what it saves.** Each part checks the code out, downloads the tools, fetches its store of compiled crates and installs the system packages (Linux) or fetches the crates (Windows), as the one job did once. That is 3 to 5 minutes more runner time for each extra part and no more wait: the parts run beside one another. Three things were shortened so that this costs less:

- *Make room on the disk* (Linux: 3 minutes of deleting what the runner image carries and the build does not use) now runs in the background while the tools are installed; a step before the first compile waits for it.
- `crown` is installed and run only by the part that builds with it.
- On Windows only the unit-test part installs GStreamer.

**The part of the window on Windows has no `servoshell.exe`.** `.\mach build` looks for `target\debug\servoshell.exe` after any build, to copy the ANGLE and Visual C++ DLLs next to it, and stops with "No Servo binary found" if it is not there. The part that builds `preck-shell` alone has no servoshell, so it first makes an empty file of that name; nothing in the part runs it.

**When the Windows download is offered.** It is offered only when every step of the workflow passed, the unit tests and the window checks (`uia-dump` among them) included. The window checks do not run on the offered file itself: the window part builds a `preck-shell.exe` of its own, from the same commit with the same command. The offered one, built by the build part, is only run with `--check`, beside servoshell's page load and the media probe. The unit tests and the window checks are other parts now, so the work is split in two: the build part collects the programs, runs them from the collected copy and runs the media probe, as before, and hands the collected folder on as an internal artefact that lives one day (`windows-programs-staged`, which nothing points to); a job of its own, `Windows download` (it needs all the parts, `if: success()`, a push to `dev` only), then uploads it as `windows-test-build-<commit>` and says where it is. When any part fails, that job does not run and nothing is offered ([The Windows download](../../checks.md#the-windows-download), "When").

**Adding a test step.** Write it in the place its command takes in the alphabetical order, with `if: ${{ !cancelled() && github.job == '<part>' }}` where `<part>` is `build`, `unit`, `engines`, `pages` or `boa` on Linux and `build`, `window` or `unit` on Windows; put it in the part whose time it adds the least to, add its row to the crate's page ([Tests of each crate](../../checks.md#tests-of-each-crate)), and add a line for it to the list of its part above. A step that needs the build of its part (the checks after `./mach build`) keeps `steps.<id>.conclusion == 'success'` in its condition, as before. A new part is a row of `PARTS` in `etc/ci/builds_needed.py`, a job like the others, its id in the `needs` of the job that deletes older stores (on Windows also of `Windows download`), its name in [The required checks](../branch-protection.md#the-required-checks) (`etc/ci/check_checks_doc.py` fails until all of that is done) and, by the owner or the orchestrator, in the two rulesets.

**Times.** Before and after on three runs each: [Before and after issue #477](../history/times.md#before-and-after-issue-477).

## Features and tests

`./mach test-unit --features <list>` passes the list on to Cargo, also with `-p`; without `--features spidermonkey` it tests the Boa build (issue #2209). With `spidermonkey` and `-p` it does not pass it on as it is (issue #2806): it adds `--no-default-features` and names the default features of each tested package of the workspace again, with `spidermonkey` and `js_jit` in place of `boa`, unless you give `--no-default-features` yourself. `./mach check`, `clippy` and `cargo-fix` pass the list on with `-p` as well (issue #907). With `-p` and `spidermonkey` they ask for `--no-default-features` too, because the default features stay on otherwise and both engines would be on. `./mach test-scripts` holds what Cargo is given in these cases, and the filter `size_of::` of the Boa glue step (`python/servo/feature_tests.py`).

A test behind both a system and a feature (for example `cfg(windows)` in a module that a feature compiles) can be missed by every step, and no check looks for this: reading the sources cannot tell, because the two gates can stand in different files, a feature can be on by default or through another package of the same command, and the filter of a step leaves tests out. Telling it for certain means listing the built test programs on both systems with each feature and comparing the lists with what the steps run, which is more builds and a second list to keep, so it is not done. When you add such a test, look for its name in the log of the step on that system.
