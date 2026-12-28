<!-- Copyright (c) Preck.Dev

     This Source Code Form is subject to the terms of the Mozilla Public
     License, v. 2.0. If a copy of the MPL was not distributed with this
     file, You can obtain one at https://mozilla.org/MPL/2.0/. -->

# Security releases of the code that we pin

Issue [#931](https://github.com/preck-dev/project-sisu/issues/931). Most of the code in this browser is written by others and pinned in `Cargo.lock`. When one of them mends a fault, everybody can read what the fault was, and our users have it until we release. SpiderMonkey 153.9 was on crates.io on 9 December 2026 and was noticed on 23 December, because our watch read only the commits of Servo. This page says how a release is noticed now, and how fast we mean to be.

## The goal

**From the day a fault of high or critical impact is public to our release that mends it: 3 days.**

- **It counts** when Mozilla, or the project that the code is from, calls the impact high or critical, and a web page can reach the code in a published build.
- **The clock starts** when the advisory or the mended version is public, whichever is first. It does not wait for Servo to take the change, nor for a package on crates.io: if there is none after a day, we take the change into a fork of ours.
- **The clock stops** when the release is published, not when the change is on `dev`.
- **Everything else** (moderate and low impact, code that a page cannot reach) goes into the next release, within 30 days.
- **When we miss it,** the issue of that release says by how much and why.

It is a goal for ourselves and no promise to users; [SECURITY.md](../SECURITY.md) promises no dates. For comparison: Mozilla's advisory for 153.9 is of 8 December 2026, and our release 0.3.1 of 24 December, 16 days later. One of those days was work; on the others nobody knew.

## The check

`etc/ci/security_releases.py` compares `Cargo.lock` on `dev` with what has been published. A scheduled job runs it several times a day. It prints nothing when nothing is new, it needs no language model, and it only reads.

| Source | What it reports |
| --- | --- |
| crates.io | A newer release of SpiderMonkey (`mozjs`, `mozjs_sys`), WebRender, Stylo, cssparser, Boa, Wasmtime, Skrifa, the font check, ANGLE and the decoders of pictures: the newest of all, and the newest in the line that we have. It says which version Servo has, so a release that Servo has not taken is seen too |
| [Mozilla's advisories](https://github.com/mozilla/foundation-security-advisories) | The entries for code that we share with Firefox. An entry counts by the name of its component (JavaScript, WebRender, CSS) or, in an advisory of our ESR, by the files that the change for its bug touched. An entry for SpiderMonkey counts only if our version does not have the change |
| Mozilla's commits to WebRender and Stylo, on the branch of our ESR | Each one. We pin forks of the two, and the version number of a fork does not say what it lacks. These commits are there days or weeks before the advisory |
| The advisories on GitHub of Wasmtime, Boa, Servo, Skrifa and the decoders | Those whose range holds our version, and those of the last 14 days that do not say. They are there on the day of the release |
| [osv.dev](https://osv.dev), which holds RustSec and GitHub's advisories | Known faults of every package in `Cargo.lock`, days after the release at times. Those on the `ignore` list of `deny.toml` are left out, and so are notes that a package is unmaintained. It also reads packages that are in `Cargo.lock` and in no build, because no feature turns them on; the `Dependencies` check leaves those out |

**Sound and video.** Published builds are made with `--media-stack dummy` and hold no decoder for them ([licences-native.md](licences-native.md#4-gstreamer-the-decision)), so there is none to watch. The check reads the release workflow and reports if that changes.

**A source that cannot be read** is named under `NOT CHECKED`, in the first run of the day (UTC) in which it fails. Later runs of that day do not repeat it, so their silence says nothing about that source: no output means that nothing is new in what could be read, and that every failure has been named that day. Each of Mozilla's advisories counts as a source of its own here. People type these files, so one may be written in a way that the check cannot read; the others are read all the same, and that one is tried again in every run until it can be read.

### Running it

```sh
python3 etc/ci/security_releases.py                              # everything that is open now
python3 etc/ci/security_releases.py --state FILE                 # only what this file does not know yet
python3 etc/ci/security_releases.py --as-of 2026-12-09T22:30:00Z # what a first run at that moment would have said
```

The scheduled job uses `--state`. The file holds what has been reported; delete it and the next run starts again as a first run, which leaves out advisories and commits older than 14 days, except those for a SpiderMonkey that we do not have yet. It does not say that it left them out; if Mozilla edits such an advisory later, its entries are reported then, as new. Without a token GitHub allows 60 questions an hour, and a run needs about 20, a few more on the day of an advisory; the script uses `GITHUB_TOKEN` or `GH_TOKEN` if one is set.

**Run it at least once in the late evening, UTC+1.** 153.9 appeared on crates.io at 19:31 on 9 December. A run in the morning would have found it on the 10th.

### What to do with a report

1. Read what the fault is and whether a page can reach the code in a published build. The report sorts by names and versions; it does not know what we build. Our WebRender, for one, is built without `swgl`.
2. If it counts for the goal, open an issue that names the day the clock started, and go on with [a single fix between merges](decisions/0001-servo-fork-layout.md#a-single-fix-between-merges) or a new pin, and then a [release](releasing.md).
3. If it does not, say why in one line where the report is kept. It is not reported again. A patch release of Wasmtime is taken all the same (next section).

### A patch release of Wasmtime

Issue [#2123](https://github.com/preck-dev/project-sisu/issues/2123). The builds on Boa run `WebAssembly` on Pulley, Wasmtime's interpreter. Pulley is a tier 2 target there, so a fault in it [need not get an advisory](decisions/0003-boa-and-wasmtime.md#pulley-is-tier-2-and-wasmtimes-security-promise-is-for-tier-1). The check still reports the new release, by its version. **We take every patch release of the line that we pin (48 now), with or without an advisory, and none waits for the monthly merge of Servo.**

**Who reads it:** the maintainer who merges Servo, or whoever stands in for them, within a day of the release. They read the release notes and also what changed in the code. The notes are not enough: those of 48.0.0 to 48.0.12 never name Pulley, and 48.0.11 changed Cranelift's back end for it.

```sh
git clone --bare --filter=blob:none https://github.com/bytecodealliance/wasmtime.git
git -C wasmtime.git diff v48.0.11 v48.0.12 -- Cargo.toml pulley cranelift ':!cranelift/filetests' \
    crates/component-util crates/core crates/cranelift crates/environ crates/fiber crates/jit-debug \
    crates/jit-icache-coherence crates/unwinder crates/versioned-export-macros crates/wasmtime
```

These are the folders of all the packages of Wasmtime and Cranelift in our `Cargo.lock`, and `Cargo.toml` for the versions of what they use. If the lock file gains such a package (`grep -E '^name = "(wasmtime|cranelift|pulley)["-]' Cargo.lock`), its folder is added here. A test of the list: from `v48.0.3` to `v48.0.4` it must show `cranelift/frontend/src/frontend/safepoints.rs`, where a corruption of the garbage-collected heap was mended.

**How fast,** counted from the day the release is published:

| What the release mends | The pin is moved on `dev` | Our release |
| --- | --- | --- |
| A fault in Pulley, in Cranelift's back end for it, or in another part of Wasmtime that a page's module can reach in the builds on Boa | Within 2 days | Within 3 days, the goal above, if a published build runs `WebAssembly` on Wasmtime. Otherwise with the next release |
| Anything else (WASI, the component model, Winch, other processors) | Within 7 days | With the next release |

- **Nobody else rates a fault in Pulley for us,** so it counts as one of high impact unless the reader can say why it is not. When in doubt, the first row holds.
- **An advisory never makes it slower.** If the `Dependencies` check is red because of one, the move comes before other work.
- **The move is a pull request of its own,** as [decision record 0003, section 4](decisions/0003-boa-and-wasmtime.md#4-who-may-move-a-pin-and-how) says. Its text says what was read, which row holds and why.

### What it does not see

- **A fault that is mended without a word:** no advisory, and a commit outside WebRender and Stylo. The new release of a watched package is still reported.
- **Entries of Firefox's own advisory that name another component,** when the ESR has no entry for them. Mozilla's names mislead at times: a fault in Stylo can stand under "Layout".
- **C and C++ code inside other packages** (SQLite, AWS-LC, zlib, Zstandard), unless RustSec or GitHub has an advisory for the package.
- **What the newest release still has.** It reads `dev`. A change that is on `dev` and not released is the business of the goal above.

### Tests

The `Style` check runs `python3 etc/ci/security_releases.py --self-test`, without a network. Its first test is the case that the issue is about: with the pins `mozjs` 0.29.0 and `mozjs_sys` 153.8.0-1, a run in the evening of 9 December reports 153.9 and its faults, a run an hour before the release reports the advisory alone, and a run on 7 December reports nothing.

The same was tried on the real sources on 24 December 2026 with `--as-of 2026-12-09T22:30:00Z`, which takes `Cargo.lock` as it was on `dev` that evening. It reported `mozjs` 0.29.1 and `mozjs_sys` 153.9.0-0 as new, and 11 entries for SpiderMonkey in advisory mfsa2026-138. The 240 advisories of 2025 and 2026 that Mozilla had published by 15 December 2026 were all read, with the same names, titles, impacts and bug numbers that a full reader of YAML finds.
