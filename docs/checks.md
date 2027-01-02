<!-- Copyright (c) Preck.Dev

     This Source Code Form is subject to the terms of the Mozilla Public
     License, v. 2.0. If a copy of the MPL was not distributed with this
     file, You can obtain one at https://mozilla.org/MPL/2.0/. -->

# Automated checks and branch protection

Every pull request to `dev` or `main` of `preck-dev/project-sisu` is checked for code style, for dependencies and their licences, for a sign-off on each commit, for Rust lints, and for whether the browser builds and passes its tests on Linux and on Windows. The same checks run again on every push to `dev` or `main`. Pull requests land on `dev`, and `main` moves only at a release, which is a pull request from `dev` into `main` (`docs/decisions/0002-dev-and-main.md`). This page says what each check does and how to run the same thing on your own machine; the pages that it links say the rest.

The workflows follow `docs/decisions/0001-servo-fork-layout.md`, section 6 ("What must be true before #4 adds our workflows" and "What our checks are built from"), and `docs/decisions/0002-dev-and-main.md` for the two branches. The three build and test workflows began with issue #16; how to build by hand is in [building.md](building.md).

## The checks

The ruleset of `dev` requires 16 checks and that of `main` 15, each the name of a job of these six workflows ([The required checks](checks/branch-protection.md#the-required-checks) has the names, and which one `main` leaves out).

| Workflow | Workflow file | What it looks at | Typical run time |
| --- | --- | --- | --- |
| `Style` | `.github/workflows/style.yml` | Listed below the table | 2 min 10 s |
| `Dependencies` | `.github/workflows/dependencies.yml` | Licences, banned crates, security advisories and sources of every crate in `Cargo.lock`; that no code that a content process on Windows could reach calls `OpenProcess`; that every crate that can bring C, C++ or assembly into a program is on a list; and that the three licence pages are what `cargo-about` writes for the current `Cargo.lock` | 6 min 50 s (1 min 15 s of it before the licence pages; the pages add 5 min 30 s, see [Dependencies](#dependencies)) |
| `Sign-off` | `.github/workflows/sign-off.yml` | The commit messages of the pull request | 10 s |
| `Clippy` | `.github/workflows/clippy.yml` | Rust's lints (`./mach clippy`) over the whole workspace, and over our own crates with their tests | 8 min, and about 3 min more for our crates and their tests |
| `Linux build and test` | `.github/workflows/build-linux.yml` | Debug builds of servoshell on Ubuntu, on Boa (the default) and on SpiderMonkey, their smoke tests, the script tests and the unit tests, and the same page rendered by both, in five parts that run at the same time, each a check | 18 to 22 min (about 41 before issue #477) |
| `Windows build and test` | `.github/workflows/build-windows.yml` | Listed below the table; four parts, each a check | 17 to 24 min (about 41 before issue #477) |

What `Style` looks at:

- Servo's tidy lints
- the formatting of Rust, Python and TOML files
- the lists of files that call the JavaScript engine directly
- the contrast of the window's colours
- the claims the documents make about screen readers
- the licence header on every file of ours
- that only one module opens connections to other computers

What `Windows build and test` looks at:

- A debug build of servoshell on Windows (without GStreamer)
- its smoke test and the unit tests
- the build-check pages rendered by a build of it on Boa
- in four parts that run at the same time

A check has the `name:` of its job.
`Style`, `Dependencies`, `Sign-off` and `Clippy` are one job each (`Clippy` passes without linting when nothing needed building, [Documents only](#documents-only)).
`Linux build and test` and `Windows build and test` are names of workflows and not of checks: each is a first job that says what has to be built (`Linux changed files`, `Windows changed files`) and the **parts that run at the same time** ([The parts of the two build workflows](#the-parts-of-the-two-build-workflows), issue #477), and each of these jobs is required by its own name. On `dev` so is `Linux build-check pictures compared`, a job of `Linux build and test` that compares the build-check pictures when neither part did and is skipped otherwise.
A push to a pull request takes 15 runners (Linux 6, Windows 5, `Clippy` 1, and the three others), and a change of documents only takes 6 (the two first jobs, `Clippy`, and the three others).
Do not rename a job without changing the rulesets with it.

None of the six workflows has a `paths:` filter. A required check that a filter skips never reports, and a pull request that waits for it can never be merged. They therefore run on every pull request, whatever it changes, a change to documents included. For a pull request that changes only documents, the parts are skipped, which counts as passed, and `Clippy` passes without linting ([Documents only](#documents-only)).
A draft runs only part of the two builds, and its first jobs have other names, so it never counts as checked ([Drafts](checks/drafts.md)).

These other workflows are **not** among the six and make no required check:

- `.github/workflows/release-build.yml`: it does not run for pull requests or pushes, only when a release is published (or by hand), and it attaches a Linux archive and a Windows zip of the browser window to that release ([Releases](#releases)).
- `.github/workflows/release-checks.yml` (issue #2121): what a release has to pass and takes too long for every pull request: every shape of WebAssembly module ends within the compiler's limits, in a release build on Linux and Windows. It runs for a pull request into `main`, which is a release, and by hand (from the Actions page, or by pushing a branch whose name begins with `release-checks/`). [releasing.md](releasing.md), step 18.
- `.github/workflows/codeql.yml`: it scans the code once a week ([Code scanning](checks/code-scanning.md#code-scanning)).
- `.github/workflows/windows-start-loop.yml`: it is started by hand ("The start loop" under [What every workflow has in common](checks/workflows.md#what-every-workflow-has-in-common)).
- `.github/workflows/job.yml`: it is started by hand too and runs one script of a branch ([Jobs by hand](#jobs-by-hand)).
- `.github/workflows/windows-lockdown.yml` (issue #944): it runs `cargo test -p preck-process` on `windows-11-arm` and `windows-2025`, so that the pieces of the Windows lockdown are shown on Windows 11 and Windows Server 2025 beside the Windows Server 2022 of the Windows check. It runs for a pull request into `dev` or `main` that changes `preck/process/` or the workflow itself, and at no other time. Windows 10 has no runner and is tried by a person.

### Style

Servo's tidy lints, formatting, and our own rules for the sources and documents. Run it here:

```sh
./mach test-tidy --no-progress --all
python3 etc/ci/check_checks_doc.py   # each other step runs the script that its name gives
```

[The steps of the Style check, and what each does](checks/style-steps.md#the-steps-of-the-style-check).

### Dependencies

`cargo deny` with `deny.toml` (licences, banned crates, advisories, sources), the licence pages, and no `OpenProcess` where a content process could reach it. Run it here:

```sh
cargo deny --locked --all-features check
python3 etc/ci/licence_pages.py check
python3 etc/ci/check_no_openprocess.py
```

What it does in full, and why: [Dependencies](checks/dependencies.md).

<a id="licence-pages"></a>
**Licence pages.** A licence file that a package does not hold itself is copied into `etc/licences/`, and no page is made with a download (issue #1950). `about.toml` names the copy and its SHA-256 sum. There are `etc/licences/iced-LICENSE` for the `iced_*` packages, the `accesskit-*` files for AccessKit's and `krilla-LICENSE_MIT` for `krilla`. **Renew a copy** when such a package moves to a new version:

1. Take the commit that the new package names in its `.cargo_vcs_info.json` (in Cargo's cache, `~/.cargo/registry/src/*/iced_core-<version>/`).
2. Download the file at that commit over the copy, without changing a byte: `curl -fsSL -o etc/licences/iced-LICENSE https://raw.githubusercontent.com/iced-rs/iced/<commit>/LICENSE`.
3. If the file has changed, put `sha256sum etc/licences/iced-LICENSE` into each entry of `about.toml` that names it, and a changed copyright line into `etc/ci/licence_pages.py`. Write the commit into the comment in `about.toml`.
4. `python3 etc/ci/licence_pages.py write`, and commit the pages.

**No new C or C++ unseen** (issue #1244): every crate that can bring C, C++ or assembly into a program is on a list ([what the step does](checks/dependencies.md#no-new-c-or-c-unseen)).

### Sign-off

Every commit that a pull request adds needs a `Signed-off-by` line, as `git commit -s` writes it. See the lines of your commits here (the page has the loop that judges them as the check does):

```sh
git log origin/dev..HEAD --format='%h %s%n%(trailers:key=Signed-off-by)'
```

What it does in full, and why: [Sign-off](checks/sign-off.md).

### Clippy

Rust's linter on the whole workspace and on our crates with their tests, with each warning an error, and checks that the builds on Boa and without content processes still compile. Run it here:

```sh
./mach clippy --locked -- -- --deny warnings
./mach clippy --locked --all-targets -p preck-broker -- -- --deny warnings  # one of our crates, with its tests
```

What it does in full, and why: [Clippy](checks/clippy.md).

### Documents only

A pull request into `dev` that changes only documents that no build or test reads skips the builds. Exactly when: [Documents only](checks/documents-only.md).

### Drafts

A draft runs only part of the two builds and never counts as checked; marking it ready, or the label `full-checks`, runs the whole: [Drafts](checks/drafts.md).

### The parts of the two build workflows

Which part runs what, and how to add a test step: [The parts of the two build workflows](checks/build/parts.md).

### The required checks

The ruleset of `dev` requires 16 checks and that of `main` 15, by the names of the jobs. The list, and how to change the rulesets with it: [The required checks](checks/branch-protection.md#the-required-checks).

### Linux build and test

```sh
RUSTFLAGS='-D warnings' ./mach build --use-crown --locked --features spidermonkey
xvfb-run ./mach smoketest
./mach test-scripts
./mach test-unit
```

Every step and how to run it, the window's checks and the tests of our crates included: [Linux build and test](checks/build/linux.md).

### Windows build and test

```bat
.\mach build --media-stack dummy --use-crown --locked --features spidermonkey
.\mach smoketest
.\mach test-unit
```

Every step and how to run it: [Windows build and test](checks/build/windows.md).

### The Windows tree of the browser window

What `uia-dump` compares, and what to do when it fails: [The Windows tree of the browser window](checks/build/windows-tree.md).

### The Windows download

A push to `dev` offers the programs of the Windows build as a download, for testers. What is in it and how it is checked: [The Windows download](checks/windows-download.md).

### Releases

`release-build.yml` builds a published release and attaches the download to it. How: [Releases](checks/releases.md).

### Tests of each crate

`./mach test-unit` runs the tests of Servo's crates and covers none of the crates under `preck/`, so each of those has a `cargo test` step of its own in the workflow. Each crate has a page with a table that has one row for each command, in alphabetical order of the command, so that a pull request that adds a test adds a row of its own and does not touch the rows of another. A command is written as the workflow runs it, less `--locked` and `-- --nocapture`. `etc/ci/check_checks_doc.py`, a step of [Style](#style), fails if these tables and the `cargo test` steps of `.github/workflows/build-linux.yml` and `build-windows.yml` disagree, in the commands, in the systems or in the order. **To add a test:** add its step to the workflow (where its command falls in the alphabetical order) and one row to the table on the crate's page. A crate with no page yet gets one, and a line in this list.

- [`ipc-channel-fork`](checks/tests/ipc-channel-fork.md) (our fork)
- [`preck-blocker`](checks/tests/preck-blocker.md)
- [`preck-broker`](checks/tests/preck-broker.md)
- [`preck-dom-trial`](checks/tests/preck-dom-trial.md)
- [`preck-fonts-check`](checks/tests/preck-fonts-check.md)
- [`preck-headless`](checks/tests/preck-headless.md)
- [`preck-js`](checks/tests/preck-js.md)
- [`preck-js-measure`](checks/tests/preck-js-measure.md)
- [`preck-media`](checks/tests/preck-media.md)
- [`preck-process`](checks/tests/preck-process.md)
- [`preck-shaping-check`](checks/tests/preck-shaping-check.md)
- [`preck-shell`](checks/tests/preck-shell.md)
- [`preck-uia-check`](checks/tests/preck-uia-check.md)
- [`preck-wasm-compiler`](checks/tests/preck-wasm-compiler.md)
- [`preck-wasm-requests`](checks/tests/preck-wasm-requests.md)
- [`script_tests`](checks/tests/script_tests.md)
- [`servo-media-av1`](checks/tests/servo-media-av1.md)
- [`servo-media-mf`](checks/tests/servo-media-mf.md)
- [`servo-media-rust`](checks/tests/servo-media-rust.md)
- [`servo-script-bindings`](checks/tests/servo-script-bindings.md)

#### Web platform tests on Boa

The Linux part `servoshell on Boa` runs five directories of them and compares with a list of what fails: [Web platform tests on Boa](checks/web-platform-tests.md).

## The window with pages in content processes

Both builds run the window's checks and page tests a second time in the other mode (Linux with `--multiprocess`, Windows with `--one-process`): [what that covers](checks/window-processes.md).

## What runs on every pull request, and what does not

What the checks run on every pull request, why, and what each leaves out: [What runs on every pull request](checks/what-runs.md).

## Known limits

The checks do **not** run:

- a release build (`--release`);
- the Web Platform Tests, but for five directories on the Boa build;
- Servo's `test-devtools`, its C API tests, and the build of `libservo` with the oldest supported Rust version;
- macOS, Linux on ARM, Android and OpenHarmony;
- code coverage and benchmarks;
- `./mach package`;
- on Windows 10, anything: no runner has it.

A test behind both a system and a feature can be missed by every step, and no check looks for this ([features and tests](checks/build/parts.md#features-and-tests)). Why each is left out, what it would cost, and what to do when a runner runs out of memory or disk: [What runs](checks/what-runs.md).

## The servers that a check starts

A check does not guess how long a server of its own takes to start: it waits until it answers. How, and which steps: [The servers that a check starts](checks/servers.md).

## What every workflow has in common

The rules of the workflows: their triggers, permissions, stores, pinned actions and tools, runners and time limits. No secrets. **Concurrency:** a new push to a pull request cancels the run it makes out of date; a cancelled run of a push to `dev` means that a newer commit took its place. **Downloads that break off** are tried again. All of it: [What every workflow has in common](checks/workflows.md).

## Jobs by hand

The workflow `Job` (`.github/workflows/job.yml`, issue #758) runs one script of a branch on GitHub's standard machines: mutants, Web Platform Tests before and after a change, a probe. It starts only by hand and no ruleset requires it.

**Everything about it is public**: the branch, the script, the inputs, the log, the summary and the results. Put nothing into them that may not be read by anyone: no secret, no private address or path, nothing that belongs to other people.

**Start it.** Push a branch whose name begins with `job/`, holding your script, and start the workflow on that branch:

```
git push origin HEAD:refs/heads/job/mutants-broker
gh workflow run job.yml --ref job/mutants-broker -f commit="$(git rev-parse HEAD)" \
  -f script=etc/job/mutants.sh -f system=linux -f minutes=120 -f parts=8
gh run list --workflow job.yml --branch job/mutants-broker
gh run watch <run>
gh run download <run> --dir results
git push origin --delete job/mutants-broker
```

`system` is `linux`, `linux-arm` or `windows`; `minutes` is 1 to 300 (60 if not given), `parts` 1 to 100. The script gets `JOB_PART`, `JOB_PARTS`, `JOB_SYSTEM` and `JOB_RESULTS`, and what it writes into `$JOB_RESULTS` is kept for 7 days. The rest (what the script finds, disk, the store, how many run at once, when the branch is deleted): [Jobs by hand, the details](checks/jobs-by-hand.md).

## The build cache

<a id="the-parts-own-stores-issue-592"></a>
`sccache` keeps the compiled crates between runs, one store for each part of the build workflows. How it works, what is stored and how to clear it: [The build cache](checks/build-cache.md).

## How long they take

The checks start together, so the time a contributor waits is that of the slowest, which is a part of one of the two build and test workflows (18 to 24 minutes, [before and after issue #477](checks/history/times.md#before-and-after-issue-477)). The figures of earlier runs, of time, memory and disk, are in [history](checks/history/times.md).

## Other pages

- The checks: [the steps of Style](checks/style-steps.md), [Dependencies](checks/dependencies.md), [Sign-off](checks/sign-off.md), [Clippy](checks/clippy.md)
- The two builds: [the parts](checks/build/parts.md), [Linux](checks/build/linux.md), [Windows](checks/build/windows.md), [the Windows tree of the browser window](checks/build/windows-tree.md), [the window with content processes](checks/window-processes.md), [the Windows download](checks/windows-download.md), [Web platform tests on Boa](checks/web-platform-tests.md)
- The workflows: [what they have in common](checks/workflows.md), [what runs](checks/what-runs.md), [drafts](checks/drafts.md), [documents only](checks/documents-only.md), [the build cache](checks/build-cache.md), [the servers that a check starts](checks/servers.md), [jobs by hand](checks/jobs-by-hand.md), [releases](checks/releases.md), [code scanning](checks/code-scanning.md)
- [Branch protection and the required checks](checks/branch-protection.md)
- [How we know that nothing runs for `servo-upstream`](checks/servo-upstream.md)
- Tests of a crate: the list under [Tests of each crate](#tests-of-each-crate)

What only tells the past:

- [The build cache: figures and measurements](checks/history/build-cache.md) (issues #403 and #592).
- [How long the checks took](checks/history/times.md), with the memory and disk they used.
- [How the Sign-off exceptions were tried](checks/history/sign-off.md).
- [The parts of the build workflows: how they were tried](checks/history/parts.md).
- [The Windows tree of the window: times and trials](checks/history/windows-tree.md).
- [Releases: times and trials](checks/history/releases.md).
- [The Windows download: sizes and trials](checks/history/windows-download.md).
- [Earlier figures, trials and faults](checks/history/tries.md).

## Branch protection

The rulesets of `dev` and `main`, the commands that change them and what each setting does: [Branch protection](checks/branch-protection.md).

## A chain of pull requests

Pull requests that are all reviewed and change the same lines can run their checks side by side, in place of one after the other:

- The later one takes the branch of the earlier one in, before that is on `dev`, and settles the conflict there.
- The earlier one lands with a **merge commit** and not as a squash. git then knows that the later branch holds it already. After a squash it does not know that, and neighbouring lines conflict again, which costs the later one all its checks (it happened to pull request 985 after 1049).
- The later branch must have exactly one merge base with `dev` (`git merge-base --all origin/dev <its head>` prints one line): GitHub refuses a branch with two, although git merges it cleanly. So it takes in neither `dev` nor `main` by itself while it waits.
- Each commit of a chain needs its own `Signed-off-by` line, because all of them come to `dev`.
- The order is kept, and before the later one lands, `git diff origin/dev <its head>` shows only its own changes and what `dev` has gained.
- When a pull request of a chain was squashed by mistake, a merge with `git merge -s ours <its last head>` on top of `dev`, landed as a merge commit, tells git the same afterwards. It must not change a file that the squash brought: the squash has the tree that a merge would have had.
