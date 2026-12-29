<!-- Copyright (c) Preck.Dev

     This Source Code Form is subject to the terms of the Mozilla Public
     License, v. 2.0. If a copy of the MPL was not distributed with this
     file, You can obtain one at https://mozilla.org/MPL/2.0/. -->

# Drafts

**Why (issue #1120).** A draft needs to know whether it compiles and whether its tests pass, and not yet everything on both systems. Builds for drafts keep finished pull requests waiting.

**What a draft runs.** For a draft pull request into `dev`:

- `Style`, `Dependencies`, `Sign-off` and `Clippy`, whole;
- on Linux the parts `build` (the build and the smoke tests) and `unit`; the parts `engines`, `pages` (which also runs the window's checks) and `boa` and the comparison of the two builds' pictures are left out;
- on Windows the part `unit`, and only if the change concerns Windows. With it goes `window` for a change in `preck/shell` or `preck/uia-check`, and `build` for one in another crate under `preck/`, because the unit tests of our own crates are steps of those parts. If nothing concerns Windows, no Windows part runs.

A change **concerns Windows** when a changed file is `Cargo.toml`, `Cargo.lock` or `rust-toolchain.toml` of the root, `build-linux.yml` or `build-windows.yml`, a `.ps1` file, or has `windows` in its path; when it is Rust that chooses code by the system (`cfg(windows)`, `cfg(unix)`, `target_os = "windows"` or `"linux"`, `target_family`, `windows_sys`, `winapi`), before or after the change; or when its crate is built differently by system (its `Cargo.toml` has a `[target.…]` section for one, or its `build.rs` chooses code by the system). It is a guess from the text: what it misses is found when the pull request is marked ready.

The rule is `etc/ci/builds_needed.py`, which also holds the list of the parts.

**The required checks do not pass from a short run.** In a short run the first job of each build workflow has another name: `Linux changed files (draft)` and `Windows changed files (draft)`. The rulesets require the names without `(draft)`, which the head of such a run does not have at all: GitHub shows them as expected and not reported.

**The whole.** Marking the pull request ready runs everything on the same head (`ready_for_review`). A draft gets the whole with the label `full-checks`: adding it starts the builds again (`labeled`), and every later push runs the whole while the label is there. From a command line: `gh api repos/preck-dev/project-sisu/issues/<number>/labels -f 'labels[]=full-checks'`. GitHub cannot start a workflow for one label only, so adding any other label to a pull request starts its two build workflows again too (and cancels the runs in progress). Taking the label off starts nothing.

A short run that is cancelled this way before it ended, by marking the draft ready or by a label, leaves failed or cancelled checks on the head, some under the unevaluated text of their job's `name:` (`needs.changes…`). None of them is a required name; the checks of the new run are the ones that count.

Pushes to `dev` and `main` and pull requests into `main` run everything.
