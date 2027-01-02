<!-- Copyright (c) Preck.Dev

     This Source Code Form is subject to the terms of the Mozilla Public
     License, v. 2.0. If a copy of the MPL was not distributed with this
     file, You can obtain one at https://mozilla.org/MPL/2.0/. -->

# 0003: How Boa and Wasmtime enter the tree

- **Status:** proposed; it becomes the decision when its pull request is merged
- **Date:** 9 December 2026; section 10 added on 21 December 2026 (issue [#516](https://github.com/Preckster/project-sisu/issues/516)); section 11 added on 23 December 2026 (issue [#708](https://github.com/preck-dev/project-sisu/issues/708))
- **Issue:** [#34](https://github.com/Preckster/project-sisu/issues/34)
- **Builds on:** [the plan for replacing SpiderMonkey with Boa](../design/boa-swap.md), section 3, and [0001](0001-servo-fork-layout.md)
- **Used by:** #36 (the two engines behind the `boa` feature), #37 (baselines), #38 (Test262), #39 (the first slice of the stand-in), #40 (the no-new-machine-code test), #42 (the first monthly merge)

The plan replaces SpiderMonkey with Boa for JavaScript and Wasmtime for WebAssembly, and keeps both engines buildable side by side until Boa passes the gate of milestone 10. This record says how the two new engines are depended on: which version, from where, with which Cargo features, who may change that, and what changes in `deny.toml`. Every later issue pins what this record says.

**One finding shapes most of it.** Boa 0.22.0 as published cannot be in the same `Cargo.lock` as SpiderMonkey. [Section 1](#1-what-the-scratch-branch-found-boa-as-published-does-not-fit-into-this-lock-file) shows why. The fork of Boa is therefore needed for the first issue that adds Boa (#36), and not only for the four changes the plan names.

**What was looked at,** on 9 December 2026:

| | Version | Commit |
| --- | --- | --- |
| This repository | branch `dev` | `48e19d9` for the final run of [section 9](#9-what-was-run-to-check-this-record); `e61b8e4` for the earlier runs. The two differ by #31, which adds `preck/headless`: `deny.toml` is the same in both, and the lock file differs by that one package. |
| Boa | 0.22.0, released 28 August 2026 | tag [`v0.22`](https://github.com/boa-dev/boa/tree/v0.22), `337a3668a0dc86dd401ea20906e782249a64a228`. The crate `boa_engine` 0.22.0 on crates.io was packaged from this commit (its `.cargo_vcs_info.json` names it). Boa's `main` was at `4c56bfe` (8 December 2026), 73 commits later. |
| Wasmtime | 48.0.11 and 51.0.1, both released 4 December 2026 | tags [`v48.0.11`](https://github.com/bytecodealliance/wasmtime/tree/v48.0.11), `4a166e807614dfd4fd21a7deff9b53983e1b7651`, and [`v51.0.1`](https://github.com/bytecodealliance/wasmtime/tree/v51.0.1), `af88975` |
| SpiderMonkey | `mozjs` 0.28.0, `mozjs_sys` 153.8.0-0 | as pinned in `Cargo.toml` and `Cargo.lock`. Servo's `main` (`b26e81f`, 9 December 2026) pins the same. **Since 23 December 2026: `mozjs` 0.29.2, `mozjs_sys` 153.9.0-1** ([#921](https://github.com/preck-dev/project-sisu/issues/921), security fixes); nothing below changes, because `icu_capi` is still `=2.1.2`. |
| Tools | Rust 1.99.1 (`rust-toolchain.toml`), `cargo-deny` 0.20.2 | |

Claims taken from another project's pages carry a number in square brackets that points to the list of sources at the end.

## The decision in brief

| Question | Boa | Wasmtime |
| --- | --- | --- |
| What is pinned | 0.22.0: the tag `v0.22`, commit `337a366`, with our commits on top. The pin is the full id of a commit on our branch. | 48.0.11, on the long-term-support line 48 |
| Where it comes from | **A fork that we keep,** in a repository of its own, as a Git dependency pinned by `rev`. Not crates.io: the published crate does not fit into this lock file. Not a copy in the tree. | **crates.io, unchanged,** pinned with `=` |
| Where the repository is | It does not exist yet. Creating it is the owner's step: [question 1](#8-questions-for-the-owner). #36, #39 and #40 wait for it. | Nothing to create |
| Our changes | One topic per change, each its own commits on the branch `preck-0.22`, listed in a file in the fork. Eight are known: the range of ICU4X versions (needed now), the private functions for the stand-in, the plan's four, and the two that milestone 2 added. | None. Needing one means a human author or a fork ([section 3](#3-wasmtime)). |
| Offered upstream | Nothing, until the owner decides ([questions 2 and 3](#8-questions-for-the-owner)). Boa has no written rule on AI-written contributions; a maintainer has closed issues for being AI-generated. Workers never open, or comment on, anything in Boa's repositories. | Nothing. Wasmtime's repository forbids AI agents to open pull requests or to comment, and its project requires a human who answers for every contribution. |
| Cargo features | `annex-b`, `float16`, `xsum`; default features off. `temporal` cannot be switched on while SpiderMonkey is in the tree; `intl_bundled` is on since 21 December 2026 ([section 10](#10-how-the-boa-build-gets-intl-issue-516-21-december-2026)). | `cranelift`, `pulley`, `runtime`, `std`; default features off |
| Who moves the pin | Anyone, by a pull request into `dev` that does nothing else, with the evidence of [section 4](#4-who-may-move-a-pin-and-how). A move to another release line of either engine is decided in an issue first. | The same. Every patch release of the line is taken, within days ([section 4](#4-who-may-move-a-pin-and-how), "When"). |
| `deny.toml` | The fork's address in `allow-git`; `synstructure` in `skip` | `gimli`, `object` and `mach2` in `skip` |

In the root `Cargo.toml`, under `[workspace.dependencies]`, where every other dependency of the tree is declared:

```toml
boa_engine = { git = "https://github.com/<owner>/<repository>", rev = "<full commit id>", default-features = false, features = ["annex-b", "float16", "xsum"] }
boa_gc = { git = "https://github.com/<owner>/<repository>", rev = "<full commit id>" }
wasmtime = { version = "=48.0.11", default-features = false, features = ["cranelift", "gc", "gc-drc", "pulley", "runtime", "std"] }
```

The address is filled in when the repository exists, and the pull request of #36 adds these lines. From then on the current pins are read from the root `Cargo.toml`; this record gives the starting point and the rules.

## 1. What the scratch branch found: Boa as published does not fit into this lock file

The plan measured Boa and Wasmtime in a probe that is a Cargo workspace of its own (section 2.4 of the plan). For this record the two were added to this workspace, on a scratch branch, as optional dependencies of a stand-in for the crate of #35 and #36. With `boa_engine = "=0.22.0"` from crates.io, Cargo cannot write a lock file:

```console
$ cargo metadata --format-version 1 > /dev/null
error: failed to select a version for `icu_calendar`.
    ... required by package `icu_capi v2.1.2`
    ... which satisfies dependency `icu_capi = "=2.1.2"` of package `mozjs_sys v153.8.0-0`
    ... which satisfies dependency `mozjs_sys = "=153.8.0-0"` of package `mozjs v0.28.0`
    ... which satisfies dependency `js = "=0.28.0"` of package `servo-script v0.9.0 (<checkout>/components/script)`
    ... which satisfies path dependency `script` (locked to 0.9.0) of package `script_tests v0.9.0 (<checkout>/tests/unit/script)`
versions that meet the requirements `~2.1.1` are: 2.1.1

all possible versions conflict with previously selected packages

  previously selected package `icu_calendar v2.3.0`
    ... which satisfies dependency `icu_calendar = "~2.3.0"` of package `boa_engine v0.22.0`
    ... which satisfies dependency `boa_engine = "=0.22.0"` of package `preck-js v0.9.0 (<checkout>/preck/js)`

failed to select a version for `icu_calendar` which could resolve this conflict
```

**The cause.** Both engines use ICU4X, the Unicode library in Rust, and each ties itself to one minor line of it.

- SpiderMonkey: `mozjs_sys` 153.8.0-0, built with the feature `intl` as this tree builds it (`Cargo.toml:147`), requires `icu_capi = "=2.1.2"`, with the comment "keep in sync with intl/icu_capi/Cargo.toml".[1] `icu_capi` 2.1.2 requires `~2.1.1` of sixteen ICU4X crates, among them `icu_normalizer`, `icu_calendar`, `icu_collator`, `icu_datetime` and `icu_decimal`.[2]
- Boa: `boa_engine` 0.22.0 requires `icu_normalizer ~2.3.0` always, `icu_calendar ~2.3.0` for its default feature `temporal`, and `~2.3.0` or `~2.3.1` of nine more ICU4X crates for `intl`.[3][4]
- Cargo keeps one copy of a crate per compatible line. 2.1.1 and 2.3.0 are on the same line, so it cannot hold both, and `~2.1.1` and `~2.3.0` have no version in common.
- A lock file covers every feature of every member of the workspace. Putting Boa behind a feature that is off by default does not keep it out.

**It does not go away by waiting.** Servo's `main` and the `main` of `servo/mozjs` both still pin `icu_capi = "=2.1.2"` on 9 December 2026,[1] so the monthly merge brings no relief. No release of Boa matches either: 0.21.0 and 0.21.1 require `icu_normalizer ~2.0.0`.[3] And when SpiderMonkey does move to another line of ICU4X, the question returns with other numbers.

**The plan counted these crates as compatible.** Its section 2.4 says that 26 of the packages Boa and Wasmtime need are "in the tree at a compatible version, which Cargo unifies". That was read off two lock files; it was not tried in one workspace. For the ICU4X crates it does not hold.

**What follows.**

1. **Boa's requirements have to be widened, in our fork, from the first day.** With the seventeen ICU4X requirements in Boa's root `Cargo.toml` changed from `~2.3.0` and `~2.3.1` to `>=2.1.1, <2.4`, Cargo resolves the workspace, with ICU4X staying at the 2.1 line that SpiderMonkey pins, and Boa builds and runs against it ([section 9](#9-what-was-run-to-check-this-record)). No file of Boa's source changes. This is the topic `icu-range` in [section 2](#the-changes).
2. **`temporal` cannot be switched on.** `temporal_rs` 0.2.6, which Boa's `temporal` feature needs, requires `icu_calendar ^2.2.1`;[5] SpiderMonkey's side requires `~2.1.1`. Cargo refuses, with the widened range too.
3. **`intl` and `intl_bundled` cannot be switched on.** With the widened range, Cargo refuses because Boa asks `icu_decimal` for a feature, `unstable`, that `icu_decimal` 2.1.1 does not have. That is the first obstacle; nothing behind it was tried. **Changed on 21 December 2026: [section 10](#10-how-the-boa-build-gets-intl-issue-516-21-december-2026) puts `intl_bundled` on, on ICU4X 2.1.**
4. **Each monthly merge of Servo has to look at `icu_capi`.** If a merge moves it to a line outside `>=2.1.1, <2.4`, or Boa moves to a release that needs something newer than SpiderMonkey's line, the lock file cannot be written until the fork's range and Boa's code fit again.
5. **The constraint ends with milestone 10,** when `mozjs` leaves the tree. Until then our Boa follows the ICU4X line that SpiderMonkey pins.

## 2. Boa

### The pin

Boa 0.22.0, the tag `v0.22`, commit `337a3668a0dc86dd401ea20906e782249a64a228`, plus our commits. It is the release the plan measured, the newest release, and the only one Boa's project supports besides its `main`: "Until we reach the 1.0 version, we only support the latest 0.x release and the current `main` branch."[6]

What `dev` pins is the full id of one commit on our branch `preck-0.22`, written as `rev` in the root `Cargo.toml`. A branch name or a tag is never used there: a `rev` cannot move under us. The first pin is the commit of the topic `icu-range`.

One open fault at the pin is worth knowing before milestone 6c: in 0.22.0 "a dropped Context is never freed once the host has called a module's export", reported with a measurement of about 210 KB per context, and not present in 0.21.1.[7]

### Where our changes live

In a fork of Boa in a repository of its own, public, so that Cargo can fetch it without credentials. **The repository does not exist. Creating it is the owner's step,** and [question 1](#8-questions-for-the-owner) gives the choices. Whichever is chosen, this holds:

- **Branch `preck-0.22`,** cut from the tag `v0.22`. It is the default branch of the repository. Its name matches none of the branch names Boa's workflows are written for (`main` and `releases/**`).[8]
- **Its first commit removes Boa's `.github/` directory.** Workflows that arrive with another project's files run here ([0001](0001-servo-fork-layout.md), section 6). Boa has twelve workflows; among them are ones that run on a schedule, on a release and on `pull_request_target`.[8] This commit is ours and is never offered upstream.
- **The branch only moves forward.** No forced push and no deletion, so that every commit `dev` has ever pinned stays reachable and old commits of `dev` keep building. A ruleset like the one on `servo-upstream` says so (`docs/checks.md`); the owner or the orchestrator applies it.
- **A change reaches the branch through a pull request in the fork,** reviewed like one here, with every commit signed off. The pull request says which of Boa's own tests were run and gives the Test262 totals (the command comes from #38).
- **Then a pull request here moves the pin** ([section 4](#4-who-may-move-a-pin-and-how)). A change to Boa and its use in `preck-js` are two pull requests, in that order.

### How each change is kept apart from upstream's code

The rules are those of 0001, section 4, applied to Boa.

- **One topic per change.** A topic has a short name, and every commit of it starts its subject with that name in square brackets: `[icu-range] Accept the ICU4X line that SpiderMonkey pins`. `git log --oneline v0.22..preck-0.22` then reads as a list of our changes, and `git log --grep='^\[interrupt\]' v0.22..preck-0.22` gives one of them.
- **The whole difference is one command:** `git diff v0.22..preck-0.22`.
- **A list in the fork.** A file `PRECK.md` at the root of the fork has one row per topic: what it does, why we need it, the upstream issue or pull request on the same subject, and its state (ours only; not offered; offered; taken from upstream; dropped). A commit that starts or ends a topic changes the row with it.
- **New code goes into new files** where the change allows it. Edits to Boa's files are kept small: no reformatting, no renaming, no moving, no marker comments.
- **A topic gets a Cargo feature of its own only if it changes what existing code does or what it costs at run time** (the interrupt's check in the interpreter loop, for instance). With the feature off, our Boa then still behaves as 0.22.0, and its Test262 totals can be compared with upstream's.
- **A new Boa release means a new branch.** `preck-0.23` would be cut from the tag `v0.23`, and each topic that is still needed is applied to it again as one commit. Topics that upstream has taken are dropped. The old branch stays.

### The changes

Eight topics are known. The first two are needed in milestone 1.

| Topic | What it does | First needed by | Boa's project on the same subject, 9 December 2026 |
| --- | --- | --- | --- |
| `icu-range` | Widens the seventeen ICU4X requirements in the root `Cargo.toml` to `>=2.1.1, <2.4` ([section 1](#1-what-the-scratch-branch-found-boa-as-published-does-not-fit-into-this-lock-file)). With the features of [section 6](#6-cargo-features) only `icu_normalizer` is in use. | #36 | Nothing. Boa pins one ICU4X line on purpose. Ours only, for as long as SpiderMonkey is in the tree. |
| `raw-handles` | Opens the private functions the stand-in needs to turn a raw pointer back into a counted handle: `JsObject::into_raw` and `from_raw` ([`jsobject.rs:87-104`](https://github.com/boa-dev/boa/blob/v0.22/core/engine/src/object/jsobject.rs#L87-L104)), the same pair on `JsSymbol` ([`symbol.rs:266-290`](https://github.com/boa-dev/boa/blob/v0.22/core/engine/src/symbol.rs#L266-L290)) and on `JsBigInt` ([`bigint.rs:363-385`](https://github.com/boa-dev/boa/blob/v0.22/core/engine/src/bigint.rs#L363-L385)), all `pub(crate)` today, and a way to read and rebuild the 64-bit form of a `JsValue`, which exists only inside one module ([`nan_boxed.rs:396-430`](https://github.com/boa-dev/boa/blob/v0.22/core/engine/src/value/inner/nan_boxed.rs#L396-L430)). The pairs on `Gc` and on `JsString` are public already. The functions on objects exist only when Boa's feature `jsvalue-enum` is off, which it is. | #39 | Nothing found. |
| `host-objects` | Internal methods for host objects: objects whose get, set, define, delete, enumerate, prototype and extensibility operations are Rust functions (the plan, 4.6) | Milestone 6e | Asked for in an issue that a maintainer closed as AI-generated.[9] Asked again, and discussed with a maintainer, who proposed a Rust-native proxy type ("`JsNativeProxy`") and said: "There are no tasks to implement this, just something we thought it would be nice to have but not a priority."[10] A pull request is open and waits for review.[11] Its description speaks of "the property internal methods"; `WindowProxy` and `Location` need the prototype and extensibility operations as well. |
| `foreign-buffers` | Array buffers over memory that Boa does not own, for WebAssembly memories and WebGPU (the plan, 4.3 and 4.5) | Milestones 6a and 8 | An issue, and an open pull request on which a maintainer asked for changes on 4 August 2026.[12] |
| `interrupt` | A way to stop running script from outside (the plan, milestone 7) | Milestone 7 | An issue open since 2023: "we have plans to support this".[13] Two pull requests were closed, one because the maintainers want something that can also suspend and resume the engine;[14] two more are open and wait for review.[15] |
| `collector-control` | For the heap of the calling thread: a settable threshold in bytes, a switch for the rule that raises the threshold after a collection, the collector's counters (bytes allocated, collections, live allocations), and a way to free the whole heap before the thread ends (the plan, 4.1). Telling the collector how much Rust memory hangs off an object, which this row used to include, is the topic `gc-external-memory`. | Milestone 2 | Declined for the present collector: "I actually wouldn't want to touch the GC right now because we'll eventually replace it with the one being developed in the Oscar's repo."[16] |
| `gc-from-ref` | `Gc::from_ref`, an `unsafe` function that makes a counted handle from a reference to the value inside a `Gc` allocation, on 64-bit targets. Servo's DOM code does this about 1,100 times (`Dom::from_ref` and `DomRoot::from_ref`). | Milestone 2 | None known; nobody has been asked. |
| `gc-external-memory` | Adds bytes that are held outside the heap to the count that the collector compares with its threshold, and takes them out again: the way to tell the collector how much Rust memory hangs off an object (the plan, 4.1). Split from `collector-control`, which it needs. | Milestone 2 | Not asked for separately. The answer given for `collector-control` is about any change to the present collector.[16] |

**A topic is written only when its milestone needs it, and upstream is read first.** If Boa has merged something that does the job, we take that (by moving to the release that has it, or by picking its commits onto our branch) and do not write our own.

### What is offered upstream

**Today, nothing.** Offering a change is a public statement to another project, and [section 5](#5-what-the-two-projects-say-about-contributions-written-with-ai-tools) shows that Boa's maintainers do not want what an AI wrote. Whether, when and by whom Boa is approached is the owner's decision ([questions 2 and 3](#8-questions-for-the-owner)).

What the fork is prepared for, if the answer is yes:

- **Offerable:** `raw-handles`, `host-objects`, `foreign-buffers` and `interrupt`. None is specific to a browser. Each is kept as its own topic, free of the others, so that a person can read one and take it upstream.
- **Not offerable:** the removal of `.github/` and `icu-range`, which are ours by nature; and `collector-control`, which Boa's project has declined for the collector it intends to replace.
- **Nothing in the plan depends on Boa accepting anything.** The fork works without upstream's consent; the cost is carrying it (the plan, risk R2).

### Boa's collector is to be replaced, and that touches the plan

Boa's project is building a new collector in a repository of its own, `boa-dev/oscars`. A note by a maintainer of 10 October 2026 measures the present one, recommends a design in which collection happens only at safepoints and handles are checked by the borrow checker, and says of the public interface: "Embedder-facing `JsObject`/`JsValue` handles become rooted. This is a breaking change, so it needs its own RFC with migration notes."[17]

The plan's memory model (4.1) is built on what the present collector does: any handle outside the heap is a root, and nothing has to be registered. The probe's 16 checks were run on that. The new design removes exactly this property. So:

- **A Boa release that replaces `boa_gc` is not taken by moving the pin.** It needs a decision record of its own, because it means either redoing milestone 2 on the new model or keeping the present collector in our fork.
- **This is the likeliest way we come to carry part of Boa alone,** and the plan's risk R14 asks what that would take. The fork holds all of Boa's source and history at the pin, and our build never fetches from upstream, so nothing breaks on the day upstream goes another way. What we would then own: the collector (4,305 lines at 0.22) for certain, and, if we stopped taking releases altogether, the language itself, with a standard that changes every year and 572 Test262 tests that fail today. Security fixes are ours to pick either way: Boa supports only its newest release and `main`,[6] so a fix made after 0.23 is out does not reach 0.22 unless we carry it over.
- **The Test262 run of #38 is the guard.** It is repeated for every change to our branch, so a fork that drifts is seen in numbers.

## 3. Wasmtime

### The pin

Wasmtime 48.0.11 from crates.io, unchanged: `wasmtime = "=48.0.11"`. Everything the plan needs from Wasmtime is in its public interface (the plan, 2.3).

**Why 48 and not 51, which the plan looked at.** Wasmtime releases a new major version on the 20th of every month. "Each release that is a multiple of 12 is considered an LTS release and is supported for 24 months. Other releases are supported for 2 months."[18]

| | 48 | 51 |
| --- | --- | --- |
| Released | 20 August 2026 | 20 November 2026 |
| Security fixes until | August 2028 | January 2027 |
| What staying supported costs | Patch releases, which "are guaranteed to maintain API and behavior backwards-compatibility"[18] | A new major version every month or two, each of which "reserves the right to break both behavior and API backwards-compatibility"[18] |

Nothing of ours calls Wasmtime before milestone 8, apart from one test (#40). Pinning 51 would mean a move to a new major version every month or two, long before there is WebAssembly code of ours to gain from it, and each move can change the duplicates in `deny.toml`. On 48 the same months cost patch releases only. The next long-term line is 60, due on 20 August 2027, a year before 48 ends.

**What was checked for 48.0.11,** since the plan's links are to 51.0.1:

- Every row of the plan's table 2.3 was looked up in the source at `v48.0.11` and is there: the Pulley interpreter and its target `pulley64`, the flag that keeps Pulley's code from being made executable, ahead-of-time compilation and loading, memory supplied by the host, access to a memory's bytes, `ExternRef` over `Send + Sync` values, epoch interruption, the same tier 1 proposals (garbage collection and exception handling included), threads at tier 2 and unsupported on Pulley, and Pulley itself at tier 2.[19]
- The plan's no-new-machine-code probe, built against 48.0.11 with nothing else changed, passes all 8 checks under the ban and all 5 without it ([section 9](#9-what-was-run-to-check-this-record)).
- Wasmtime 48 needs Rust 1.95; this tree pins 1.99.1.
- In this workspace, 51.0.1 brings the same four duplicates as 48.0.11, so the choice makes no difference to `deny.toml`.

### No fork, and what a needed change would take

Wasmtime is not forked. If a later milestone finds that it needs a change in Wasmtime, there are two ways, and both are costly: a person writes it and answers for it upstream ([section 5](#5-what-the-two-projects-say-about-contributions-written-with-ai-tools)), or we carry a fork across Wasmtime's releases. Either is decided in an issue, with the owner, before any work.

### Pulley is tier 2, and Wasmtime's security promise is for tier 1

The plan runs all WebAssembly in content processes on Pulley (4.8). Wasmtime's project says: "Bugs must affect a tier 1 platform or feature to be considered a security vulnerability",[20] and promises "CVEs and security releases" for tier 1.[21] Pulley is tier 2 at 48.0.11 and at 51.0.1.[21] A fault in Pulley that lets a module out of its sandbox is therefore, by Wasmtime's own rules, an ordinary bug: no advisory has to be published for it, and the `Dependencies` check, which reads advisories, would not turn red.

This record does not change the plan's choice of Pulley; the ban on new machine code leaves no other. It records the consequence: for WebAssembly, the process sandbox of the roadmap is the line of defence that counts, and whoever moves the Wasmtime pin reads the release notes and the changed code for Pulley fixes and does not rely on advisories alone.

## 4. Who may move a pin, and how

**Who.** Anyone who can open a pull request. Nobody moves a pin in passing: not inside another change, and not by running `cargo update`.

**How.** A pull request into `dev` that does only this:

- changes the `rev` or the version in the root `Cargo.toml`;
- carries the change `Cargo.lock` needs for it, and nothing else in `Cargo.lock`;
- changes `deny.toml` if the duplicates changed, each entry with a comment saying which crate brings it;
- has a title that says so (`Move Boa to <short id>`, `Move Wasmtime to 48.0.12`), and passes the three checks.

**What it shows,** in its text:

| Move | Evidence |
| --- | --- |
| Boa, to a newer commit of the same branch | The pull request in the fork that made the commit. The Test262 totals before and after, from the command of #38, with any difference explained. The both-engines tests of #39 passing under each feature. |
| Wasmtime, to a patch release of the same line | The release notes and the changed code read, with the fixes that touch Pulley, Cranelift's Pulley back end or the runtime named. The no-new-machine-code test of #40 passing. |
| Either, to another release line (Boa 0.23, Wasmtime 60) | An issue first, in which a maintainer agrees to the move. For Boa: the topics applied again on a new branch, the changelog read for what the stand-in uses, the kernels of #37 run again. For Wasmtime: the rows of the plan's table 2.3 checked again. |
| Boa, to a release with another collector | Not by this procedure; see [section 2](#boas-collector-is-to-be-replaced-and-that-touches-the-plan). |

**When.**

- **A security advisory against the pinned version.** The `Dependencies` check reads the advisory database afresh at each run (`docs/checks.md`), so it turns red on every pull request until the pin has moved. The move comes before other work.
- **A security fix on Boa's `main`.** It is picked onto our branch as a commit of its own, with `git cherry-pick -x`, and the pin moves.
- **A new patch release of Wasmtime 48,** with or without an advisory: always taken, in a pull request of its own, and not kept for the monthly merge of Servo. The maintainer who merges Servo, or whoever stands in for them, reads the notes and the changed code within a day of the release. If it mends a fault in Pulley, or in another part that a page's module can reach, the pin moves within 2 days of the release; otherwise within 7. [Security releases](../security-releases.md#a-patch-release-of-wasmtime) has the rule in full, with the time for our own release. (Changed on 28 December 2026, issue [#2123](https://github.com/preck-dev/project-sisu/issues/2123). Before, a release without an advisory waited for the merge of Servo.)
- **A new Boa release:** an issue is opened to weigh it. Nothing follows a release by itself.
- **The monthly merge of Servo:** whoever makes it checks whether `icu_capi` moved ([section 1](#1-what-the-scratch-branch-found-boa-as-published-does-not-fit-into-this-lock-file)).

## 5. What the two projects say about contributions written with AI tools

The roadmap says that most of this project's code is written by AI agents. Both projects were read with that in mind.

### Wasmtime, and the Bytecode Alliance

Wasmtime's repository has a file for AI agents, the same at 48.0.11 and at 51.0.1:[22]

> NEVER open pull requests to [Wasmtime]; that may only be done manually by humans. […]
>
> NEVER comment on or review pull requests, issues, etc... on [Wasmtime]; that may only be done manually by humans. […]
>
> NEVER list any agent, model, or tool (AI-powered or otherwise) in a "co-authored-by" annotation in a commit message. Only human contributors can be authors and accept the associated accountability.

The Bytecode Alliance's policy, in its governance repository since 30 April 2026, is the rule behind it:[23]

> Contributors may use whatever tools they would like to craft their contributions, but there must be a human in the loop. Contributors must read and review all LLM-generated code or text before they ask other project members to review it. The contributor is always the author and is fully accountable for their contributions.

It covers code, "RFCs or design proposals", "Issues or security vulnerabilities" and "Comments and feedback on pull requests". It "bans agents that take action in our digital spaces without human approval". It also forbids using AI tools for issues labelled "good first issue".

### Boa

Boa has **no written rule.** Its contribution guide is the same at `v0.22` and on `main` (`4c56bfe`) and does not mention AI, language models or generated code; the repository has no file for AI agents; the organisation has no shared `.github` repository.[24] The guide does say: "Should you wish to work on an issue, please claim it first by commenting on the GitHub issue that you want to work on it."

**In practice, issues that a maintainer takes to be AI-generated are closed.** Three cases from 2026, each closed as "not planned" on the day it was opened, each time by the same maintainer:

- "Expose a minimal host API for exotic objects with named/indexed properties", 6 September 2026. The reply, in full: "No AI generated issues, please."[9] The subject is our topic `host-objects`.
- "Array.prototype Operations Fast-Path Optimization", 29 March 2026: "ai slop".[25]
- A report about the project's workflows, 21 March 2026: "I'm sorry but I'm just gonna consider this as LLM spam."[26]

Requests on the same subjects that were written and argued by a person are treated differently: the second request for host objects got a design discussion with the same maintainer,[10] and outside pull requests for buffers and for the interrupt are under review.[12][15]

### What follows for us

1. **No worker opens an issue, a pull request, a discussion or a comment in a repository of `boa-dev` or of `bytecodealliance`,** and none claims an issue there. For Wasmtime that is their written rule. For Boa it is what their maintainers have shown they want. Reading is fine.
2. **A contribution to either project needs a person** who has read it, understands it, can answer questions about it, and sends it under their own name. This project is managed mainly through AI, so whether there is such a person is a question for the owner ([question 3](#8-questions-for-the-owner)). Until there is, nothing is offered.
3. **The same holds for a security fault we find in either engine.** The Bytecode Alliance's policy names vulnerability reports explicitly. Such a finding goes to the owner, who reports it.
4. **We plan as if nothing of ours is taken.** The fork of Boa carries every change. For Wasmtime we use the public interface as it is.
5. **We take from upstream freely.** The licences allow it. Boa is offered under the Unlicense or the MIT licence. The browser takes it under the MIT licence, which is on the list in `deny.toml`; the Unlicense is deliberately not on the list. Wasmtime is under Apache 2.0 with the LLVM exception, which is on the list.
6. **In a fork that is a GitHub fork, `gh` aims pull requests at the parent** (0001, section 0, cost 1). With Boa's maintainers on record as above, a pull request opened there by mistake would cost more than one opened at Servo. This weighs on [question 1](#8-questions-for-the-owner).

## 6. Cargo features

Default features are switched off for both crates and every feature is named, so that moving a pin cannot change the set without anyone noticing.

### Boa

| Feature | | Reason |
| --- | --- | --- |
| `annex-b` | **on** | Boa's "additional ECMAScript features for web browsers",[4] off by default. Annex B of the language standard is what browsers must implement on top of the core: `escape` and `unescape`, `String.prototype.substr`, HTML-like comments, the older rules for functions in blocks. Pages depend on it. With it on, `typeof escape` is `"function"` and `'abcdef'.substr(1, 3)` is `"bcd"` on our Boa ([section 9](#9-what-was-run-to-check-this-record)). |
| `float16`, `xsum` | **on** | Two of Boa's three default features: `Float16Array` and `Math.sumPrecise`. The SpiderMonkey build has both. |
| `temporal` | **off** | Boa's third default feature. It cannot be resolved next to SpiderMonkey ([section 1](#1-what-the-scratch-branch-found-boa-as-published-does-not-fit-into-this-lock-file)). The SpiderMonkey build has `Temporal`; the Boa build will not. |
| `intl`, `intl_bundled` | **off on 9 December; `intl_bundled` is on since 21 December 2026, [section 10](#10-how-the-boa-build-gets-intl-issue-516-21-december-2026).** The rest of this row is what was decided on 9 December | **The `intl` choice is: neither, for now, because neither can be resolved next to SpiderMonkey** ([section 1](#1-what-the-scratch-branch-found-boa-as-published-does-not-fit-into-this-lock-file)). The SpiderMonkey build is built with `intl`; on our Boa `typeof Intl` is `"undefined"`, `(1234.5).toLocaleString('en-US')` gives `"1234.5"` where SpiderMonkey gives `1,234.5`, and `'I'.toLocaleLowerCase('tr')` ignores the locale. Had both been possible, the choice would have been `intl_bundled`: it is what Boa's own Test262 figures are measured with, and it needs no data of ours. See below for what this leaves open. |
| `experimental` | off | Proposals that are not yet in the standard. Boa's Test262 tester switches it on; a browser should not let pages come to depend on them. |
| `jsvalue-enum` | off | The slower value representation for platforms where the default does not work. The functions of the topic `raw-handles` exist only without it. |
| `system-time-zone`, `native-backtrace`, `deser`, `either`, `embedded_lz4`, `flowgraph`, `trace`, `fuzz`, `js` | off | Tools for embedders, debugging and Boa's own WebAssembly build. An issue that needs one says why and adds it by the procedure of section 4. |

**What the `intl` and `temporal` rows leave open.** The plan's risk R12 treats `Intl` as one of the things Boa has off by default and we would switch on. While `mozjs` is in the tree it is not. No page runs on Boa before milestone 5, so milestone 1 loses nothing. But the comparison of the two builds from milestone 5 on, and the gate of milestone 10, which loads real sites, will see every page that calls `Intl`. This needs an issue of its own before milestone 5, and the ways out that can be seen today are these:

- carry `Intl` in our fork on the ICU4X line that SpiderMonkey pins (the size of that is not known; the first obstacle is the `unstable` feature of `icu_decimal`);
- accept the gap until SpiderMonkey has left the tree, and list the tests and sites it costs by name, as the gate of milestone 10 allows;
- wait for SpiderMonkey to reach the line Boa's `Intl` is written for, which is not in our hands.

Boa's `Intl` takes its data from a buffer of serialised data,[27] and SpiderMonkey's ICU4X uses data compiled into the crates, so the two cannot share data in any case.

### Wasmtime

| Feature | | Reason |
| --- | --- | --- |
| `runtime` | **on** | Running modules. |
| `cranelift` | **on** | Wasmtime's compiler is also what turns a module into Pulley bytecode (the plan, 2.3). It runs as ordinary code and creates no executable memory, which the probe confirms under the ban. |
| `pulley` | **on** | Builds the interpreter in on hosts where Wasmtime would otherwise use machine code. |
| `std` | **on** | Required by the three above. |
| `wat` | off | The text format is not part of the web's interface. It also brings a fifth duplicate, a second `wasm-encoder`. Tests carry their modules as bytes, with the text in a comment (#40). |
| `gc`, `gc-drc`, `gc-null`, `gc-copying` | off for now | Needed "to compile or run Wasm that uses" reference types, typed function references or garbage collection.[28] Milestone 8 will need `gc` and one collector; it chooses then. |
| `threads` | off | Pulley does not support the threads proposal (the plan, 4.5). |
| `winch` | off | A second compiler to machine code. |
| `component-model`, `component-model-async`, `wit-parser`, `compile-time-builtins`, `stack-switching` | off | Not part of the web platform. |
| `async`, `cache`, `parallel-compilation`, `pooling-allocator`, `profiling`, `coredump`, `debug-builtins`, `debug`, `addr2line`, `demangle`, `backtrace`, `anyhow` | off | Conveniences and tools for servers and for debugging. Milestone 8 adds what the bridge needs, with the reason. |

## 7. `deny.toml`

Two things change. Both are made by the pull request that adds the dependencies (#36), not by the one that adds this record, which changes no manifest.

**Sources.** `deny.toml` allows Git sources from the `servo` organisation only. The fork's address is added, as one exact address and not as an organisation, so that nothing else from the same owner becomes allowed with it:

```toml
[sources]
unused-allowed-org = "allow"
# Our fork of Boa. See docs/decisions/0003-boa-and-wasmtime.md.
allow-git = ["https://github.com/<owner>/<repository>"]
```

Without the entry, `cargo-deny` 0.20.2 reports each of the nine crates that come from the fork with `warning[source-not-allowed]: detected 'git' source not explicitly allowed` and still ends with `sources ok`, because `deny.toml` does not set `unknown-git`. The `Dependencies` check would pass it. The `Style` check would not: `./mach test-tidy` treats every warning of `cargo-deny` as an error (`python/tidy/tidy.py`, `run_cargo_deny_lints`).

**The `skip` list.** With the features of section 6, `cargo-deny` finds four crates in two versions:

```toml
    # Duplicated by boa_macros (a derive helper, so no binary size increase)
    "synstructure",

    # Duplicated by wasmtime and cranelift
    "gimli",
    "object",

    # Duplicated by wasmtime, which is still on 0.6 (macOS only)
    "mach2",
```

| Crate | In the tree | Second copy | Wanted by |
| --- | --- | --- | --- |
| `synstructure` | 0.13.2, for Servo's and Stylo's derive macros | 0.14.0 | `boa_macros` |
| `gimli` | 0.32.3, through `backtrace` | 0.33.0 | `cranelift-codegen`, `wasmtime-environ`, `wasmtime-internal-cranelift` |
| `object` | 0.37.3, through `backtrace` | 0.39.1 | `wasmtime` and three of its crates |
| `mach2` | 0.7.0, for Servo's own crates | 0.6.0 | `wasmtime` |

**Four, where the plan expected eleven.** The plan's section 2.4 lists eleven second copies: `addr2line`, `gimli`, `mach2`, `num-bigint`, `object`, `r-efi`, `synstructure`, and two each of `wasm-encoder` and `wasmparser`. It counted names that appear twice across two lock files. Three things make the real figure smaller:

- **A lock file holds more than is used.** In this workspace's lock file eight crates gain a version: the four above and `addr2line`, `num-bigint`, `wasm-encoder` and `wasmparser`. The last four are not duplicates for `cargo-deny`, which follows the features that are switched on: `addr2line` 0.26.1, for one, is in the lock file only because Wasmtime's `std` feature mentions its optional `addr2line` dependency.
- **The features differ.** The probe had `wat`, which brings its own `wasm-encoder`; with `wat`, `cargo-deny` reports a fifth duplicate here too.
- **`r-efi` unifies** in this workspace.

The lock file grows from 1,158 to 1,218 packages: 52 crates that are new to the tree and the 8 further versions. `preck-js` with its `boa` feature depends on 195 packages. The default build does not see them: with the changes in place, `servoshell` depends on 838 packages, none of them Boa's or Wasmtime's.

Licences, advisories and bans needed no change: every licence of the 60 packages is on the list, and no advisory applies on 9 December 2026.

## 8. Questions for the owner

Nothing below was done or assumed. No repository was created, and nobody was contacted.

**1. A repository for our fork of Boa. This one blocks #36, #39 and #40.** It has to be public. Three ways, with a recommendation:

| | What it is | For | Against |
| --- | --- | --- | --- |
| A (recommended) | A new, ordinary repository under your account, for example `Preckster/boa`, holding Boa's history up to the tag `v0.22` and our branch | No tie to Boa's repository: a pull request or a comment cannot land at Boa by mistake, and none of Boa's workflows or settings arrive. It is how the first draft of 0001 wanted Servo kept. | It does not say "forked from" on its page; its README has to. If changes are ever offered upstream, the person who offers them needs a GitHub fork of Boa for that, which is a small thing then. |
| B | A GitHub fork of `boa-dev/boa` | Shows where the code comes from, as this repository does for Servo. Pull requests to Boa can be opened from it. | All the costs of 0001, section 0: `gh` and the website aim at the parent, commits are shared across the fork network, Boa's twelve workflows arrive on `main`. Actions would have to be switched off in its settings, and the default branch changed to ours. Given section 5, a mistake here lands in front of maintainers who have said what they think of AI-written input. |
| C | No repository: a copy of Boa in this tree, for example under `third_party/boa/` | Nothing to create. A change to Boa and its use land in one pull request. | About 240,000 lines of another project's Rust in a repository that is a fork of Servo; the `Style` check has to be taught to leave them alone; taking a Boa release becomes a merge into a subdirectory; our changes are no longer commits on top of a tag. The plan proposes a fork, and this record follows it. |

With A or B, three things are needed from the start: the repository is public; for A, no branch named `main` or `releases/…` is ever pushed to it, and for B, Actions is switched off in its settings; and a ruleset on `preck-*` forbids forced pushes and deletion. Creating the repository and setting it up need your account. The first commits (the removal of `.github/` and the topic `icu-range`) can then be made by a worker.

**2. May the Boa project be approached, and when?** There are two things one could say to them: that a browser is being built on a fork of their engine, and that four changes exist, or will, that they might want. Both are public statements in this project's name. Section 5 says how they have reacted to AI-written input. This record's suggestion is to wait until the first of the four (`host-objects`, milestone 6e) is written and tested, so that there is something concrete to show, and to follow their open pull requests on the same subjects meanwhile. Until you decide, there is no contact.

**3. Is there a person who would be the author of contributions to Boa or to Wasmtime?** Both projects require, in writing or in practice, a human who has read the change, can discuss it and answers for it. If there is none, the answer to "what is offered upstream" stays "nothing", and that is workable.

**4. A security fault found in either engine** would have to be reported by a person, through you. Is that acceptable as the rule?

## 9. What was run to check this record

Everything was run on Linux with the tree's pinned toolchain, in a checkout of a scratch branch that was not pushed. Paths in the output are shortened to `<checkout>`.

**The scratch branch.** `dev` with three additions: a stand-in crate `preck/js` (package `preck-js`) with a feature `boa = ["dep:boa_engine", "dep:boa_gc", "dep:wasmtime"]` and the three as optional dependencies; the three lines for `[workspace.dependencies]` in the root `Cargo.toml`; and, for the last run, the changes to `deny.toml` from section 7. The lock file was extended with `cargo metadata`, starting from the lock file of `dev` each time.

**A stand-in for the fork.** The fork does not exist, so a local Git repository took its place: a first commit with Boa's tree at `v0.22` (its `core/` and `utils/` directories and its root manifest, with the member list cut down to match), and a second commit, `[icu-range] Accept the ICU4X line that SpiderMonkey pins`, which is this and nothing else:

```sh
sed -i -E '/^icu_[a-z_]+ = \{ version = "~2\.3\.[01]"/ s/"~2\.3\.[01]"/">=2.1.1, <2.4"/' Cargo.toml
```

```console
$ git show --stat --format= HEAD
 Cargo.toml | 34 +++++++++++++++++-----------------
 1 file changed, 17 insertions(+), 17 deletions(-)
```

The root manifest named it as `git = "file://<path>"` with the second commit as `rev`, and `allow-git` held the same address. For `cargo-deny` it is a Git source like any other: not allowed until its address is in `allow-git`.

The first three rows, the two comparisons and the probe were run with `dev` at `e61b8e4`; the rest with `dev` at `48e19d9`. The one exception is the SpiderMonkey row: it used a debug build of `servoshell` that already existed that day, made from a branch of this repository, and was not rebuilt for this record.

| Run | Result |
| --- | --- |
| Boa 0.22.0 from crates.io, with `temporal` | No lock file: the error at the top of section 1. |
| The widened Boa, with `temporal` added | No lock file: `failed to select a version for icu_calendar`, required by `temporal_rs v0.2.6` with `^2.2.1` ("versions that meet the requirements `^2.2.1` are: 2.4.0, 2.3.0, 2.2.1") against `icu_calendar v2.1.1` from `icu_capi v2.1.2`. |
| The widened Boa, with `intl`, and again with `intl_bundled` | No lock file: "package `boa_engine` depends on `icu_decimal` with feature `unstable` but `icu_decimal` does not have that feature", with `icu_decimal v2.1.1` selected. |
| The widened Boa with the features of section 6, `deny.toml` as on `dev` | Lock file written, 1,218 packages. `cargo deny --locked --all-features check`: four `error[duplicate]` (`gimli`, `mach2`, `object`, `synstructure`), nine `warning[source-not-allowed]`, and `advisories ok, bans FAILED, licenses ok, sources ok`. Exit code 2. |
| The same with the `deny.toml` of section 7 | **Passes.** See below. |
| The same lock file, `cargo check --locked -p preck-js --features boa` | Passes: Boa from the Git source and Wasmtime 48.0.11 compile together in this workspace. |
| A program on that Boa (`ContextBuilder::new().build()`, then one line of script at a time) | `typeof escape` is `"function"`; `'abcdef'.substr(1, 3)` is `"bcd"`; `typeof Float16Array` and `typeof Math.sumPrecise` are `"function"`; `"\u1E9B\u0323".normalize("NFC").length + "/" + "\u1E9B\u0323".normalize("NFKD").length` is `"2/3"`, so normalisation works on ICU4X 2.1.1; `typeof Intl` and `typeof Temporal` are `"undefined"`. |
| The same lines in a page, on the SpiderMonkey build (`servoshell`, headless) | `typeof Intl` and `typeof Temporal` are `object`; `escape`, `Float16Array` and `Math.sumPrecise` are functions; `(1234.5).toLocaleString('en-US')` is `1,234.5`. |
| Comparison: Wasmtime 51.0.1 in place of 48.0.11 | The same four duplicates, and the same number of packages. |
| Comparison: Wasmtime's `wat` feature added | A fifth duplicate, `wasm-encoder`, and 64 packages added to the lock file where there were 60. |
| `cargo tree --locked -p servoshell -e normal,build` | 838 packages, none of them `boa_*`, `wasmtime*`, `cranelift*` or `pulley*`. `cargo tree --locked -p servoshell -i boa_engine` and `-i wasmtime`: "package ID specification … did not match any packages". |
| The plan's probe, `docs/design/boa-swap/probe`, with `wasmtime = "=48.0.11"` and nothing else changed: `cargo build --release --bin nojit`, then `nojit` and `nojit plain` | Built in 69 s. "8 checks, 0 failed." under the ban, on Linux 7.0; "5 checks, 0 failed." without it. Its lock file has `wasmtime` 48.0.11, `pulley-interpreter` 48.0.11 and `cranelift-codegen` 0.135.11. |

The run this record is for, on `dev` at `48e19d9` with the changes of section 7:

```console
$ cargo deny --locked --all-features check
advisories ok, bans ok, licenses ok, sources ok
$ echo $?
0
```

```console
$ grep -n -A2 -E '^name = "(boa_engine|wasmtime)"$' Cargo.lock
1057:name = "boa_engine"
1058-version = "0.22.0"
1059-source = "git+<the stand-in's address>?rev=<its second commit>#<its second commit>"
--
12454:name = "wasmtime"
12455-version = "48.0.11"
12456-source = "registry+https://github.com/rust-lang/crates.io-index"
```

**Not tested.**

- The real fork: it does not exist. A full clone of Boa as a Git dependency (the stand-in had only the engine's crates), and the `https://` address.
- The topic `icu-range` narrowed to the one requirement that is in use, `icu_normalizer`.
- Boa's own tests and Test262 on the widened Boa. That is #38. What was run on it is the small program above.
- `Intl` or `Temporal` on ICU4X 2.1 beyond Cargo's first refusal.
- Anything on Windows or macOS. `mach2` is a macOS crate; its duplicate was reported from the lock file on Linux.
- The build time and size of the browser with Boa in it; no part of the browser uses it yet.

## 10. How the Boa build gets `Intl` (issue [#516](https://github.com/Preckster/project-sisu/issues/516), 21 December 2026)

Sections 1 and 6 say that `intl` cannot be switched on next to SpiderMonkey, and ask for an issue of its own. This is its answer for `Intl`; `Temporal` stays off, for the reason in section 1 and one more that this section adds.

**Decision: Boa's `intl_bundled` is on, on the ICU4X 2.1 line that SpiderMonkey pins, in our fork.** The change is the topic `intl` of the fork (`PRECK.md` there; pull request [Preckster/boa#21](https://github.com/Preckster/boa/pull/21)), and the pin of this repository moves to it. `typeof Intl` is `"object"` on our Boa, and `(1234.5).toLocaleString('en-US')` is `1,234.5`.

### The three ways, and what each cost

| Way | What was found | Result |
| --- | --- | --- |
| **Boa's `intl` on ICU4X 2.1 in the fork** | Six obstacles, all small (next table). Cargo resolves the workspace, and `cargo check` and the tests below pass. The fork's own `Cargo.lock` is on 2.1 too, which needed `temporal` out of it. | **Done.** About 220 changed lines of Rust besides tests, one new data file of 29 KB, and no change to what the default (SpiderMonkey) build contains. |
| SpiderMonkey's ICU4X moved to 2.3 | `mozjs_sys` asks for `icu_capi =2.1.2` with the comment "keep in sync with intl/icu_capi/Cargo.toml", and `servo/mozjs` on `main` still does on 21 December 2026 (newest release on crates.io that day: 153.9.0-0, 9 December; 153.9.0-1 of 23 December, which we pin, asks for the same). `mozjs` comes from crates.io unchanged; to move it we would have to fork `mozjs_sys`, whose C++ is written against the `icu_capi` it pins (section "Rejected options"). | **Not feasible**: a second fork, of C++ and Rust that we do not read, to avoid six small changes in the fork that we already have. |
| `Intl` only in Boa-only builds | A lock file covers every feature of every member of the workspace (section 1), so there is no build of the workspace in which Boa's `intl` is "off" for Cargo's resolver and on for the compiler; a Boa-only build would be a second workspace with a lock file of its own, which the record rejected for milestone 3 on. And the comparison of the two engines on the same pages, which is what the milestones from 5 on are for, needs both in the same build. | **Not chosen.** |

**What had to change for 2.1** (every one of them is in the one commit of the topic, in the order in which Cargo and the compiler found them):

| Where | What | Why |
| --- | --- | --- |
| `core/engine/Cargo.toml`, `core/icu_provider/Cargo.toml`, the tool | `icu_decimal` has no feature `unstable` in 2.1 (it is the first obstacle of section 1); `icu_plurals`' is `experimental` | Names of Cargo features |
| `number_format/mod.rs`, `icu_provider/src/lib.rs`, the tool, root `Cargo.toml` | `notation: 'compact'` is `icu_experimental::compactdecimal` in 2.1 (`icu_decimal` has it from 2.2); the data of the two compact markers is a new file, `icu_experimental_compactdecimal.postcard` (29,514 bytes), made with `gen-icu4x-data icu_experimental_compactdecimal` on CLDR 48.1. The tool now takes the names of the services to make and leaves the other files alone, so the 12 files that were there (14.05 MB, made by 2.3) are as they were: ICU4X guarantees that the serde form of its data does not change inside 2.x, and the tests below read them with 2.1 | The compact formatter is `icu_experimental`'s in 2.1 |
| `date_time_format/options.rs`, `date_time_format/mod.rs` | `icu_datetime::provider::neo::marker_attrs` (2.3: `semantic_skeletons`); `at_date_time_iso` (2.3: `at_date_time`) | Names of items |
| `context/mod.rs` | The time zone provider of the context, its builder method and its accessor exist for `intl` as well as for `temporal`; the trait comes from `timezone_provider` and not from `temporal_rs` | In Boa 0.22 `intl` without `temporal` did not compile: its `DateTimeFormat` uses the time zone provider, and `Context` has it only for `temporal` |
| `Cargo.toml` of the fork | **`temporal` is out of the fork's lock file.** The feature is an empty one, `temporal_rs` is not a dependency, and no manifest of the workspace switches it on | `temporal_rs` 0.2.6 needs `icu_calendar ^2.2.1`, and the fork's own workspace has one lock file for every feature of `boa_engine` (a member there), so it could not be on 2.1 with it. (In this repository `boa_engine` is not a member, so Cargo only looks at the features that are on.) This is why `Temporal` stays off even when `Intl` is on |
| The ICU4X requirements | `~2.1.1` (the topic `icu-range` had `>=2.1.1, <2.4`); `icu_experimental` `~0.4.0` | The code is written for 2.1 now |

**Further changes that are not about 2.1** (same commit): the text of `Intl.DateTimeFormat` has an ordinary space where CLDR 42 puts U+202F before AM and PM (SpiderMonkey gives `7:00 AM` with U+0020, measured), because pages split and compare that text; `resolvedOptions().timeZone` says the name that the script gave and not ICU's short form (`utc`, `usnyc`); and the default time zone and locale are the host's choice, which is the next part.

### What the cost is

Measured on 21 December 2026 in the build container, release profile, `preck-js-measure` (`--no-default-features --features boa`: the engine and a loop that runs files), with `intl_bundled` off and on, otherwise the same. Cold build: an empty target directory, 4 jobs.

| | `intl_bundled` off | on | |
| --- | ---: | ---: | --- |
| Binary | 15,359,144 bytes | 31,467,472 bytes | +16.1 MB (14.08 MB of it is the 13 data files; the rest is code) |
| Binary, stripped | 11,994,312 bytes | 27,589,976 bytes | +15.6 MB |
| Crates compiled | 137 | 172 | +35 |
| Build, cold, 4 jobs | 45 s | 64 s | +19 s |
| Memory of a process that runs `1 + 1` (largest resident set) | 6.4 to 6.6 MB | 6.9 to 7.0 MB | +0.4 MB |
| Memory of a process that also runs `Intl.NumberFormat`, `DateTimeFormat`, `PluralRules`, `ListFormat` and `getCanonicalLocales` | | 8.3 to 8.4 MB | +1.4 MB over `1 + 1` |
| Time of that script | | 2.5 ms in the first of three runs, 0.36 to 0.39 ms in the other two | |

The data is not unpacked at start: it is a blob in the binary that is read when `Intl` first needs a locale. **The default build, the one with SpiderMonkey, does not change:** `cargo tree --locked -p servoshell -e normal,build -i boa_engine` says that `boa_engine` is not in its graph, before and after. What changes is the build with the feature `boa`, by the figures above; the lock file gains `icu_provider_blob`, `icu_locale_fallback`, `timezone_provider`, `databake` (with its derive), `erased-serde`, `critical-section` and `typeid`, and the second copy of `num-bigint` that `icu_experimental` brings is in the `skip` list of `deny.toml`.

### What the six scripts do now

The tests are in `preck/js-check/tests/intl.rs`, **one source for both engines**, so that every expected string is the one SpiderMonkey gives (it passes on both: `cargo test -p preck-js-check --test intl`, and the same with `--no-default-features --features boa`). It runs, per script of `gaps-495.md`: position 36, `Intl.getCanonicalLocales` (a list, a string, nothing, a bad tag) and `Intl.ListFormat` (conjunction, disjunction, German); positions 49 and 150, `Intl.DateTimeFormat` (long date, time in a named zone, `resolvedOptions().timeZone`, an unknown zone); position 120, `Intl.NumberFormat` (grouping, German, compact short and long, fraction digits, `toLocaleString`); position 169, `Intl.PluralRules` (cardinal, ordinal, Russian, `resolvedOptions`); position 102 only names `Intl`. The scripts themselves were deleted after #495; the tests are written from what they call. The fork has unit tests of its own for the same things (`core/engine/src/tests/intl_host.rs`).

**Test262,** with the tester of the fork (`boa_tester`, `--no-default-features --features annex-b,boa_engine/xsum`, with and without `boa_engine/intl_bundled`), Test262 at `d86b2294`, Rust 1.99.1, release:

| | Passed | Failed | Ignored | Panics |
| --- | ---: | ---: | ---: | ---: |
| The fork before (`preck-0.22` at `fcbfdc6b`) | 43,760 | 8,037 | 1,781 | 0 |
| The fork with the topic, `Intl` off (the features of section 6) | 43,760 | 8,037 | 1,781 | 0 |
| The fork with the topic, `Intl` on (`intl_bundled`) | **44,434** | 7,363 | 1,781 | 0 |

`intl402`: **26 of 3,357 pass before, 699 after** (342 ignored both times): `Collator` 65 of 65, `ListFormat` 81 of 81, `Segmenter` 79 of 79, `String` 19 of 19, `Date` 12 of 12, `PluralRules` 50 of 53, `Locale` 102 of 168 (66 ignored), `NumberFormat` 127 of 249, `DateTimeFormat` 90 of 244, `Intl` 35 of 66 (31 ignored), `BigInt` 8 of 11, `Number` 6 of 7. Outside `intl402` four tests start to pass (`built-ins/Array/prototype/toLocaleString/invoke-element-tolocalestring`, `built-ins/String/prototype/localeCompare/15.5.4.9_CE` and the two `toLocaleString-nointl` of `staging/sm`), and **three of `staging/sm` stop passing**, the same three that record 0003's test262 document found failing in Boa's published run (`test262.md`, section 5.1): `String/internalUsage.js`, `extensions/quote-string-for-nul-character.js` and `Proxy/revoked-get-function-realm-typeerror.js`. They are Mozilla's tests, guarded by `if (this.hasOwnProperty("Intl"))`, so they "pass" without `Intl` by not running, and with it they run into what Boa's `Intl` lacks: `Intl.RelativeTimeFormat`, and the full-year numeric date (below). Net: +674. The unit tests of the fork pass (1,147 in `boa_engine` with `intl_bundled`, 1,123 without; `cargo fmt --check` is clean and Clippy has no warning on a line of the topic).

### What Boa's `Intl` does not do (it is Boa 0.22's, not 2.1's)

Where it differs from SpiderMonkey, as measured with `preck-js-measure` on both: `Intl.NumberFormat` with `style: 'currency'` throws `TypeError: unimplemented`; with `style: 'percent'` it formats `0.256` as `0` (the style is not applied); `formatToParts` is not defined on `NumberFormat` and `DateTimeFormat`; a date with only numeric fields is formatted with ICU4X's short pattern, so `new Intl.DateTimeFormat('en-US').format(d)` is `1/15/20` where SpiderMonkey gives `1/15/2020` (and `de-DE` `15.01.20` for `15.1.2020`); `Intl.RelativeTimeFormat`, `DisplayNames` and `DurationFormat` do not exist. None of these is on the six scripts' path; each will show where a site uses it, and the gate of milestone 10 counts it. A follow-up ticket lists them.

**Since issue [#523](https://github.com/Preckster/project-sisu/issues/523) (21 December 2026) most of that list is done**, first in five topics of the fork (Preckster/boa#22 to #26, merged into `preck-0.22`; a sixth topic, `intl-data-21` of issue #525 below, is Preckster/boa#27, merged as `a15823b0cb586748bb4b6c2ddf7de6658af05286`; issue [#518](https://github.com/Preckster/project-sisu/issues/518) moved the pin of this repository to `85c04cbba7f4ec5852ca2b909f0f356e2508e291`, which added the topic `sloppy-caller`, Preckster/boa#28: `caller` and `arguments` of a function that is not strict read as `null` instead of throwing). The last two parts, `Intl.DisplayNames` and `Intl.DurationFormat` (Preckster/boa#31 and #32), came with the pin `2f6a217ede2b624edf2a38099ebee1c59fce5c37`, which also holds the four speed topics of issue [#561](https://github.com/Preckster/project-sisu/issues/561) (Preckster/boa#33 to #36). The order was set by use: the scripts of 155 of the 200 target sites (the front pages that could be read; counted by name, `docs/measurements/boa-vs-spidermonkey/intl_use.py`) name `Intl.DateTimeFormat` on 83, `toLocaleString(` on 58, `Intl.NumberFormat` on 52, `formatToParts(` on 44, `style: 'currency'` on 38, `toLocaleDateString(` on 34, `style: 'percent'` on 21, `Intl.ListFormat` on 19, `Intl.RelativeTimeFormat` on 17, `Intl.DisplayNames` on 15, `formatRange` on 9, `style: 'unit'` on 6 and `Intl.DurationFormat` on 1. Done:

| Topic (fork) | What Boa now does as SpiderMonkey does |
| --- | --- |
| `intl-numeric-date` | A date with numeric fields only has the full year and the CLDR skeleton's pattern: `1/15/2020` (`en-US`), `15.1.2020` (`de-DE`); so `toLocaleDateString()` and the default of `toLocaleString()`. `staging/sm/String/internalUsage` passes |
| `intl-number-style` | `NumberFormat` `style: 'currency'` (symbol, code, narrow symbol; the currency's own digits), `'percent'`, `'unit'`, and `formatToParts` |
| `intl-date-time-parts` | `DateTimeFormat` `formatToParts`, `formatRange`, `formatRangeToParts` (a range was written out in full; since issue [#2917](https://github.com/preck-dev/project-sisu/issues/2917) English dates with a written month share what is the same) |
| `intl-relative-time-format` | `Intl.RelativeTimeFormat` (`format`, `formatToParts`, `numeric: 'auto'`, three styles, `resolvedOptions`, `supportedLocalesOf`): 4,320 texts of 18 locales equal Node 22's. `staging/sm/extensions/quote-string-for-nul-character` and `Proxy/revoked-get-function-realm-typeerror` pass |
| `array-locale-separator` | `Array.prototype.toLocaleString` and the typed arrays' join with `,` as SpiderMonkey and V8 do (it was ICU's list separator, `a, b`) |
| `intl-display-names` | `Intl.DisplayNames` (all types and styles): 55,311 texts of 100 locales are the same as SpiderMonkey's |
| `intl-duration-format` | `Intl.DurationFormat`, built on `NumberFormat` and `ListFormat`, with no data of its own |

The three topics add three data files to the fork's `core/icu_provider/data/`: `icu_experimental_dimension.postcard` (287,185 bytes) and `icu_experimental_units.postcard` (817,693) for `style: 'currency'` and `'unit'`, and `icu_experimental_relativetime.postcard` (231,800) for `Intl.RelativeTimeFormat`: 1,336,678 bytes, 1.34 MB, on top of the 14.08 MB above (sizes from `git ls-tree` of `preck-0.22`; the binary was not measured again).

Test262 with `ours-intl` at `d86b2294`: **44,585** passed (it was 44,434), none lost (`test262.md`, section 8). **Not done**, each a line for a later ticket:

- `NumberFormat`: `currencyDisplay: 'name'`. (`currencySign: 'accounting'`, `formatRange` and `formatRangeToParts` came with issue [#2915](https://github.com/preck-dev/project-sisu/issues/2915).)
- **The place of the minus sign of a negative currency price.** Boa writes it in front of the symbol (`-€ 1.234,57`); `nl` has `€ -1.234,57`, `de-CH` `EUR-1'234.57` (a letter symbol), `es-CL` `EUR-1.234,57`, `he` and the `ar` locales put it after the mark. A first try with a table from CLDR was taken out again: it broke the positive `de-CH` price, the Arabic-digit locales and compact notation. Still so after issue #526 (below).
- `formatRange` of dates shortens the range for English dates with a written month only (`Jan 3 – 5, 2019`, issue [#2917](https://github.com/preck-dev/project-sisu/issues/2917)). Other languages and numeric dates have both ends in full (`1/10/2020 – 1/15/2020`), as ICU4X has no data for the ranges.
- Numbering systems whose digits the bundled data lacks (`fullwide`, `mathsans`, `segment`): `numberingSystem` and `-u-nu-` give the locale's own digits. The others are obeyed, also where the locale has no symbols for them, by numbers since issue [#2652](https://github.com/preck-dev/project-sisu/issues/2652) and by dates since issue [#2659](https://github.com/preck-dev/project-sisu/issues/2659); `en-US` with `arab` keeps its own separators in numbers.
- Found on the way, in the base and not in these topics: `NumberFormat.format(NaN)` and `format(Infinity)` threw; `hour12: false` was ignored; `th-TH` and `fa-IR` used the Gregorian calendar; the era was dropped when the fields were numeric. All are done since issue #526 (below). (Every format with a time in `zh-TW`, `zh-HK` and `zh-Hant` threw `RangeError` too; that is fixed, below.)

**`DisplayNames` and `DurationFormat` (22 December 2026).** They were measured again before they were built, in the scripts of the 200 target sites, recorded on that day. **33 sites name `Intl.DisplayNames`.** Without it, by reading the call sites: 6 construct it with no guard, so it was an exception (livejasmin, chaturbate, hulu, disneyplus, costco, chegg; on chaturbate at the top of a module, which stopped the whole module); 16 catch the error or test for it and show the code or the raw value; 9 reach it only through a formatting library; 1 loads a polyfill and 1 only lists it in a table of browser features. **`DurationFormat` is formatted with on one site** (sofascore), which tests for it and formats by hand without it; other sites only carry a library wrapper or a feature probe. The naming sites' scripts were also run on both engines in `preck-js-measure`: none reached either constructor without a real page, so these outcomes come from the source and not from a run.

The names of `DisplayNames` are made from `cldr-json` 48.2.1 by `tools/gen-display-names.py` of the fork (`display_names/names.bin`, 2.4 MB): ICU4X 2.1's data was not enough (the fork's `PRECK.md` says why). The stripped release `boa` program of the fork grows from 28,766,304 to 31,275,104 bytes (+2.5 MB) with both topics. Where `DurationFormat` differs from SpiderMonkey: a duration string such as `"PT1H"` is a `RangeError` (its parser belongs to `Temporal`, which is off), an Arabic "-1 hour" differs in the minus sign, and the prototype's properties are in another order. Test262 with `ours-intl` passes **44,746**, none lost (it was 44,588 with `85c04cbb`; `test262.md`, section 8.2).

**Issue [#525](https://github.com/Preckster/project-sisu/issues/525): the data files are made with the tool of the line that reads them.** The 12 data files had been made with the tool of ICU4X 2.3 and are read by 2.1, on the belief that the serde form of ICU4X's data does not change inside 2.x. It does: 4,277 entries of `icu_datetime.postcard` could not be deserialized by 2.1 (15 time patterns, among them `h` and `j` of `zh-Hant`, `zh-HK`, `zh-MO` and `zh-Hant-MY` and `h` of `de` and its regional forms, which is why every format with a time threw `RangeError` for Traditional Chinese; 42 date patterns of the same four locales; 4,220 month names with the attribute `1`). The fork's topic `intl-data-21` made all the files again with `gen-icu4x-data` of 2.1 (CLDR 48.2.1, time zones 2026c, as before) and has a test that reads every entry of every marker of every file (`core/icu_provider/tests/walk_markers.rs`). The tool also rewrites patterns where 2.1 gives another text than SpiderMonkey or cannot format them: the flexible day period `B` that CLDR 48 puts in the Traditional Chinese hour patterns and in the patterns of a weekday with a time (`星期日B3:23` for `{ weekday, hour, minute }` is `星期日上午3:23`); the hour-only pattern of a weekday and an hour, which had `h` and `a` in every locale and made the formatter stop on day-period names it had not loaded (a panic of a debug build for `{ weekday: 'short', hour: 'numeric' }` in `en-GB`, `de`, `fr`, `es`, `ru`, `ja`, `th`, `zh` and the Traditional Chinese locales, found by the reviewer) and is now a 24 hour pattern where the locale writes 24 hours; and the minute of the long weekday-and-time pattern (`Sunday 3:05 PM`, not `3:5`). Four locales that the 2.1 tool's list lacks (`sr-Cyrl-ME`, `yue-Hant-CN`, `zh-Hans-HK`, `zh-Hans-MO`) are listed by the tool, so the data keeps them. The data is 12.6 MB, 2.8 MB less than the 15.4 MB of the files it replaces (sizes from `git ls-tree`; the binary was not measured again). Test262 with `ours-intl`: 44,585 passed before and after, no test changes. Still different from SpiderMonkey for these locales: `timeStyle: 'short'` says `上午3:23` where SpiderMonkey says `凌晨3:23` and the text of a weekday with an hour and no minute where the locale writes 24 hours (`Sun 03` for `en-GB`, SpiderMonkey `Sun, 03`).

**Issue [#526](https://github.com/Preckster/project-sisu/issues/526): the smaller differences (22 December 2026).** Two topics of the fork (Preckster/boa#29 and #30). `NumberFormat` formats `NaN`, `Infinity` and `-Infinity`, so a script that formats a missing value goes on. `hour12` and `hourCycle` take effect. The default calendar is `buddhist` in Thailand and `persian` in Iran and Afghanistan, and the `calendar` option takes effect. An era that is asked for is written with the year, and `{ year: '2-digit' }` alone is `20` in English and German. Test262 with `ours-intl` passes **44,779** with this pin, none lost (it was 44,746 with `2f6a217e`; `test262.md`, section 8.3).

**Not done**, compared with Node 22 or SpiderMonkey:

- Padded hours in `es-ES` and `es-MX` (also `de-DE` and `en-GB` with a minute): the padding is in the time patterns that ICU4X 2.1's tool generates, and needs other data.
- The place of the minus sign in a negative currency amount (above): it needs a comparison locale by locale.
- `era: 'long'` and `'narrow'` write the abbreviation; an era without a year field is not added; `ja-JP` with an era pads the month and the day.
- A two-digit year stays in full in `fr-FR`, `ja-JP`, `zh-TW`, `ar-EG` and `th-TH`, and in every locale with a long month, with `month: 'short'` and a day (`Jan 15, 2020` in `en-US`) or with an era; in `th` and `fa` also in the date of numbers only.
- `ja-JP` with `hour12: true` writes noon as 12 where Node writes 0 (`h11`).
- A weekday with a time whose hour cycle is not the one of the locale takes another pattern (`Wednesday at 21:04`, Node `Wednesday 21:04`). So does an explicit `hourCycle: 'h11'` with a weekday in a 12-hour locale (`en-US` `Wednesday at 9:04 PM`, Node `Wednesday 9:04 PM`).
- `resolvedOptions().locale` drops `-u-hc-` when `hour12` is given.
- `de-DE` `{ hour: 'numeric', hour12: true }` is `9 Uhr PM` (Node `9 PM`).
- Where `hour12: true` moves a 24-hour locale to 12, the hour is not padded (`en-GB` `timeStyle`: `9:04:05 pm`, Node `09:04:05 pm`).
- A short weekday with an hour alone, asked for 24 hours in a locale that has them, is written as without the option (`Wed 21`, Node `Wed, 21`).

**The same pin, `662a199d0f467f98f81c35cc7cf1573154f179c3`, also held:** no built-in keeps a borrow of an object while code of the script runs ([#611](https://github.com/Preckster/project-sisu/issues/611)); `get_function_realm` is public, and a callback is entered in the function's realm ([#616](https://github.com/Preckster/project-sisu/issues/616)); a direct `eval` finds the bindings around it from everywhere ([#623](https://github.com/Preckster/project-sisu/issues/623)); the text of an arrow function that ends in a template keeps its end ([#641](https://github.com/Preckster/project-sisu/issues/641)); and three further speed topics of [#561](https://github.com/Preckster/project-sisu/issues/561) (`JSON.parse`, regular expressions, a search in a string), of which `JSON.parse` without a reviver function accepted a lone surrogate, had no limit of 128 levels and gave `Infinity` for a number that is too large, as the specification says; with a reviver, all three were as before.

**The pin after it, `098b1f191436ae5c85f35aa00fbf735eaa96fe55`, added for [#705](https://github.com/preck-dev/project-sisu/issues/705):** the cleanup job of a `FinalizationRegistry` is a type that the host can ask whether it is ready, and `Job` names every kind of job, so that a new kind does not compile in `preck/js/src/boa/jobs.rs`. The other topics that came with it are in the fork's `PRECK.md`.

**The pin `3dbbac5c7f5e18cc900b1108704688b52ef42daa` added for [#625](https://github.com/preck-dev/project-sisu/issues/625):** a getter, a setter and a proxy trap that are reached through the global object get the realm's `this`, so that script holds no global object of a window (Preckster/boa#59). The window proxy also needs a native function that can run in its caller's realm (Preckster/boa#48), which an earlier pin brought. Test262 with this pin: 44786 passed, 1546 ignored, 7246 failed, no panic.

**The pin `9f980488ff7d41fc071c581aa7f3ffdeb372187a` adds**, among what the fork's `PRECK.md` lists:

- A write through `super`, or `Reflect.set` with another receiver, gives the right value ([#1006](https://github.com/preck-dev/project-sisu/issues/1006)).
- A script or its data, however deeply nested, ends in an error that script can catch, not in the end of the process ([#517](https://github.com/preck-dev/project-sisu/issues/517); `preck/js/tests/evaluate_script.rs` shows it for data that `JSON.parse` made).
- The parser takes more scripts that are right and refuses more that are wrong ([#694](https://github.com/preck-dev/project-sisu/issues/694), [#729](https://github.com/preck-dev/project-sisu/issues/729)).
- An error that leaves evaluated text drops its values from the value stack ([#732](https://github.com/preck-dev/project-sisu/issues/732)).
- A write reaches the variable that shadows a `const` ([#883](https://github.com/preck-dev/project-sisu/issues/883)), and `++` and `--` keep a variable when they throw ([#913](https://github.com/preck-dev/project-sisu/issues/913)).
- Two panics are gone ([#979](https://github.com/preck-dev/project-sisu/issues/979)), and Miri's Stacked Borrows rules hold where an object is borrowed as its own type ([#1093](https://github.com/preck-dev/project-sisu/issues/1093)).
- Speed topics of [#561](https://github.com/preck-dev/project-sisu/issues/561).
- Two things that the browser does not use yet: a function of the host can take the global object as a getter or setter ([#912](https://github.com/preck-dev/project-sisu/issues/912)), and a host can stop a running script ([#855](https://github.com/preck-dev/project-sisu/issues/855), for which the fork holds a copy of `regress` in `vendor/regress`).

The new crates are `stacker`, `psm` and `ar_archive_writer`.

### What `Intl` tells a page: locale and time zone

Both are fingerprinting surface, so they are the host's to choose and not the engine's.

| | Boa 0.22 with `intl` | What the browser tells a page now (the SpiderMonkey build) |
| --- | --- | --- |
| Locale | `sys-locale`: the system's (`LC_ALL`, `LC_MESSAGES`, `LANG`), and `und` where there is none | `navigator.language` and `navigator.languages`: the one locale of `net_traits::get_current_locale` (the preference `intl_locale_override`, else the system's, `en-US` if it has none). `Accept-Language` is the same single value, "to reduce fingerprinting". `Intl` on SpiderMonkey reads the system's locale itself (nothing in `components/` sets its default locale from the preference), so it can differ from `navigator.language` when the preference is set; this is not changed here (measured without the preference: `en-US` in the container) |
| Time zone | `Etc/UTC`, shown as `utc`. `Date` shows the system's local time (Boa asks the `time` crate for the offset) | `Date` shows the system's local time; `Intl.DateTimeFormat().resolvedOptions().timeZone` says the system's name (measured: `Europe/Berlin` in the container) |

`docs/design/` has no rule for either beyond that single `Accept-Language`. **Decision:** on Boa, `Intl` tells a page only what the host passes to the context.

- The fork's `ContextBuilder::default_locale` and `default_time_zone` replace what the engine would read from the system; a value that is not valid makes `build` fail.
- `preck/js/src/boa/intl.rs` (`js::intl`) is the host's side in this repository: every context that `preck-js` makes gets what `set_intl_defaults(locale, time_zone)` was last given, and **until it is called, `en-US` and `UTC`**: what tells nothing, and not the system's. `preck/js/tests/intl_defaults.rs` shows it with the system's locale set to German (`LC_ALL=de_DE.UTF-8`): `Intl` still says `en-US` and `UTC`; after the call it says Swedish and `Europe/Stockholm`, and `toLocaleTimeString` shows 13:00:00 for 12:00 UTC in January and 14:00:00 in July; a locale or zone that is not valid is refused and the earlier choice stays.
- **Since issue [#1932](https://github.com/preck-dev/project-sisu/issues/1932)** `script::init` of the Boa build calls `set_intl_defaults` once, before the first runtime, with `net_traits::get_current_locale().0` and the system's IANA name. The first process finds the name out at its start (`TZ` if set, otherwise the system's setting) and gives it to content processes in their options, so that a locked-down one reads no file or registry key for it. `Date` takes its offset from the same name and the data in the program (`HostHooks::local_timezone_offset_seconds`), and its texts end with the zone's long name (the fork's topic `host-time-zone`). The browser has no setting that hides the zone. The first process gives a name on only if the data in the program knows it. A `TZ` that is a rule of POSIX and no IANA name, or a system that tells no name (such as where `/etc/localtime` is a plain file and there is no `/etc/timezone`), leaves both `Date` and `Intl` in UTC; no file is read for it. `tests/boa/time-zone` shows the same texts on both engines, on Linux and Windows.

### What follows

- **Issue #516** is closed by this pull request, which also sets the six rows of `Intl` in `gaps-495.md` to "ok" (the rows of 169/034 and 169/035 were to be looked at again after `Intl`; the scripts are deleted, so that is not part of this change).
- **Each monthly merge of Servo** looks at `icu_capi` as section 1 says, and now also at `icu_experimental` (the compact decimal formatter) and `timezone_provider`.
- **When `mozjs` leaves the tree** (milestone 10), the fork goes to a newer ICU4X line: the topic `intl` is applied again on `preck-0.23` with the 2.3 spellings (the table above, read backwards), `temporal_rs` comes back with `Temporal`, and the data file of the compact formatter is dropped (it is in `icu_decimal`'s data from 2.2).
- **The gaps of `Intl`** above were a ticket: [#523](https://github.com/Preckster/project-sisu/issues/523) did the first five topics; the lines under "Not done" are left for later tickets.

## 11. A large regular expression, and a slow one (issue [#708](https://github.com/preck-dev/project-sisu/issues/708), 23 December 2026)

Boa leaves regular expressions to the crate `regress`. Two faults came from there: `new RegExp('a|'.repeat(100000))` ended the process, and `/(?:a|b)*c/` on a text of 200,000 characters ran for minutes.

**Decision: the change for the first fault is in front of `regress`, in our fork of Boa. `regress` is not forked.** (Since the topic `interrupt` of #855, the fork holds a copy of `regress` in `vendor/regress`, for stopping a match. The change for this fault is still in front of it.) It is the topic `regexp-stack` ([Preckster/boa#63](https://github.com/Preckster/boa/pull/63), merged into `preck-0.22` as `6722b91b13c29c03f3a172b026cc47da34189e48`). The browser has it once its pin is at that commit or a later one.

### Why the process ended, and what was done

`regress` makes N alternatives into a chain of nodes N deep, and walks and drops that chain by recursion. Groups add to the depth. Its `main` branch still did so on 23 December 2026 (`a0dceab168`).

- A pattern with more than 128 `|` and `(` is compiled, and parsed where Boa only checks it, on a thread whose stack is sized to it: 4 MiB and 1 KiB for each of them. A level was measured at 820 to 950 bytes with `opt-level = 0` and at most about 180 in a release build. On wasm there is no thread, as before.
- A pattern with more than 262,144 of them is a `SyntaxError`.
- The optimiser of `regress` takes time with the square of the length of a list: in a release build `'a|'` repeated 16,384 times took 0.69 s, 100,000 times 38 s and 262,144 times 285 s. A pattern where the number of `|` and `(` times its length is over 2^26 is therefore compiled without the optimiser. The same three then take 0.009, 0.053 and 0.136 s. Matching can be slower without it: 0.28 s in place of 0.18 s for `a*c` after 4,096 alternatives, on 5,000 characters.

**Why not a fork of `regress`.** A fork is a cost for years. The check in front needs no new source in `deny.toml` and no second project whose releases we follow. It does not take the recursion away: it gives it room. A change to `regress` that walks the chain without recursion would.

### Why the match is slow

A pattern that is not anchored is tried at each of the n start positions, and each try of this one runs to the end of the text and back: the time grows with the square of n. The engine of today does the same. Seconds, on a text with no match:

| characters | 12,500 | 25,000 | 50,000 | 200,000 |
| --- | ---: | ---: | ---: | ---: |
| `regress` 0.12.0, release | 5.2 | 16 | 71 | over 200 |
| SpiderMonkey, JIT | 0.7 | 2.6 | 11.4 | 166 |
| SpiderMonkey, no JIT | 3.9 | 16.8 | 69 | 206 |

The time was not cut.

### Stopping such a match

A page in such a match can be stopped since issue [#855](https://github.com/preck-dev/project-sisu/issues/855) (24 December 2026), which also met the criterion of #708 that was left open.

**Decision: a hook in `regress`, which is copied into our fork of Boa.** It is the topic `interrupt` ([Preckster/boa#75](https://github.com/Preckster/boa/pull/75), merged into `preck-0.22` as `f1a78756e7247a02706af323f95ff97591383b60`). `regress` 0.12.0 is in the fork's `vendor/regress`, unchanged but for its manifest in the first commit, and the second adds `Matches::stop_on`, which its backtracking loop reads. So there is no new source in `deny.toml` and no second repository, but we now carry `regress` and take its later releases over by hand. The copy is 0.13.0 since #2787 (a class with the `v` flag may hold two different signs side by side). The check in front of it for large patterns (above) stays. A limit on the steps of a match was not taken: it would end matches that are only slow, and no number is right for every page.

**How a script is stopped.** Another thread sets a flag (`Context::set_interrupt_flag`; the browser hands the engine the flag behind `ThreadSafeJSContext`). The engine looks at it at every call and every turn of a loop, inside a regular expression match, and in the long loops of its built-ins. The script ends without running its `catch` or `finally`, and the context stays usable. The browser's own queue of promise jobs (`preck/js/src/boa/jobs.rs`) looks at it before each job. The browser asks only when the script is to end for good, so it never takes the flag back.

**Closing a tab.** A thread that runs an endless script never reads that its page is gone, on either engine. When the embedder closes a web view, the constellation therefore tells the background hang monitor to end each script thread that holds pages of that view only (`BackgroundHangMonitorControlMsg::ExitComponent`), and gives no new page to it. The monitor waits three seconds and signals the thread only if it has not ended by itself: the signal ends every script call, and set at once it would take `pagehide`, `visibilitychange` and `unload` away from every closed page. So an endless script goes on for those three seconds. A thread that also holds a page of another web view goes on, so an endless script in it still runs. A page that closes itself with `window.close()` is not ended this way, because its script is to run to its end.

**Cost.** Instructions of small programs in a release build, against the same fork without the topic (measured at `a0e2df9c`): +0.27% to +0.73% for loops that do something, +2.73% for an empty loop, -2.14% for `sort`.

**More of the long built-ins, since issue [#1822](https://github.com/preck-dev/project-sisu/issues/1822)** (26 December 2026). Two more pull requests of the topic, [Preckster/boa#128](https://github.com/Preckster/boa/pull/128) and [Preckster/boa#131](https://github.com/Preckster/boa/pull/131), are merged into `preck-0.22`, the second as `4532588f`; the browser has both once its pin is at that commit or a later one. They stop these on the way as well: searches in a string (`indexOf`, `includes`, `split`, `replaceAll`), the loops over the properties of an object (`Object.freeze`, `Object.entries`, the spread and others), arithmetic on integers of more than 1,048,576 bits, `BigInt` to a string and from one, `encodeURI`, `decodeURI` and their relatives, and a back reference to a long capture. `sort`, `Array.from`, and `JSON.parse` without a reviver were stopped before.

How long a script still ran after the request, in a release build (the longest of the tries, so not a bound): 12.6 ms on the six kernels of the plan (80 tries), and 47 ms in the review's probes of single built-ins. Two very large cases took longer: 243 ms for a quotient of 900 million bits, and 310 ms for `Object.freeze` of an array of 3 million elements, whose list of keys is made in one go. The two pull requests together cost +0.02% instructions on the kernels, after +0.41% for #855. Test262 lost no pass.

**What is not stopped until the call returns** (times of one call in a release build, from #855): `eval` and `new Function` of a large text (10 MB: 4.8 s); a `BigInt` literal of many digits in the source; the list of the keys of an object (3 million: 0.3 s); compiling a large regular expression; the last copy of `String.prototype.repeat` (256 MiB: 5.7 s); other string methods (`toUpperCase` of 100 MB: 1 s); and `JSON.parse` with a reviver before its first call of the reviver (20 MB: 17 s). Measured again for #1822: `eval` of 12 MB 2.2 s, `toUpperCase` 0.6 s, `JSON.parse` 6.2 s. **Decision: these stay as they are.** Each ends by itself, and takes seconds only for a text or an object of many megabytes.

### What was checked

- Test262, before and after the topic, the same results in the regular expression, string and Annex B parts that were run: none lost. This was on a head before the optimiser was switched off for large patterns, and it was not run again.
- The recorded sites were not timed. Of 9,039 compiles of regular expression literals in their scripts, 5 have more than 128 `|` and `(` (the largest has 424). Those now take a thread, about 40 µs each, and none is large enough to lose the optimiser. Patterns given to `new RegExp` were not counted.
- Not checked: the content process inside its sandbox or under a memory limit of a control group, and Windows.

## Rejected options

**Boa from crates.io, unchanged.** Not possible next to SpiderMonkey (section 1), and five further changes are known to be needed.

**An older Boa.** 0.21.0 and 0.21.1 pin ICU4X 2.0 and conflict in the same way.[3] The plan's measurements are of 0.22.0, and Boa supports only its newest release.

**Boa's `main`, by commit.** It is unreleased and still moving, it would have to be widened like the tag, and Boa's published Test262 figures are per release.

**A `[patch]` section in place of a fork.** A patch needs a source to point at, which is a fork or a copy under another name.

**A copy of Boa in the tree.** Kept as choice C of question 1, in case no repository is wanted. Otherwise as the table there says.

**Building SpiderMonkey without `intl`,** so that `icu_capi` drops out of the lock file. It would change what the default build does, which the plan forbids until milestone 10.

**Putting a changed `icu_capi` under SpiderMonkey,** so that SpiderMonkey follows Boa's ICU4X line. SpiderMonkey's C++ is written against the `icu_capi` it pins exactly, and `preck-js` passes SpiderMonkey through unchanged (#35).

**Keeping the Boa half in a workspace of its own,** with its own lock file. It works until milestone 3, when Servo's scripting crates have to build against either engine in one workspace, and then the same conflict is back with more code resting on it.

**Wasmtime 51, moved to each new release.** Section 3.

**A fork of Wasmtime.** Nothing needs one.

**Allowing the fork's owner as an organisation in `deny.toml`.** It would allow every repository of that owner as a source.

**A Cargo feature around every one of our changes to Boa.** It would put our conditions into many of Boa's files and make each later release harder to take. Features are kept for changes that alter behaviour or cost.

## Consequences for other issues

- **Owner:** the four questions of section 8. The first blocks three issues of milestone 1.
- **#35** (the seam): not affected. It adds neither engine.
- **#36** (Boa and Wasmtime behind the `boa` feature): waits for the repository of question 1. Then: the two first commits in the fork (section 2), the three lines in the root `Cargo.toml`, and the changes to `deny.toml` (section 7). Its criterion "depends on Boa and Wasmtime exactly as decision record 0003 says" means the lines at the top of this record.
- **#37** (baselines): the Boa figures can be taken with `boa_engine = "=0.22.0"` from crates.io in the probe's own workspace, which is the same source as the tag and needs no fork. Its kernels do not use `Intl`.
- **#38** (Test262): two runs are needed, and can start without the fork. One with Boa's tester as it is at `v0.22`, to reproduce Boa's published figures; its defaults are `intl_bundled`, `experimental` and `annex-b`. One with the features of section 6, which is what we build; the difference between the two should come from the `Intl`, `Temporal` and experimental tests, and the pull request says whether it does. Once the fork exists, the second run is repeated on it.
- **#39** (the first slice of the stand-in): needs the topic `raw-handles`, so it waits for the fork as well.
- **#40** (the no-new-machine-code test): Wasmtime has no `wat` feature here. The test carries its module as bytes.
- **#42** (the first monthly merge) and every monthly merge after it: look at `icu_capi` in the merged `Cargo.lock` before anything else (section 1), and say in the report whether it moved.
- **The plan** (`docs/design/boa-swap.md`) is not changed by this record's pull request. Four places in it are overtaken by what was found here and should be corrected by whoever keeps the plan: section 2.4 (the "compatible versions, which Cargo unifies" and the eleven second copies); risk R12 (`Intl` and `Temporal` are not ours to switch on while SpiderMonkey is in the tree); risks R3 and R14 (Boa's collector is being replaced, section 2); and section 4.8 or the risks (Pulley is outside Wasmtime's security promise, section 3).
- **A new issue, before milestone 5:** how the Boa build gets `Intl` and `Temporal` (section 6).
- **`docs/checks.md`** says of the `Dependencies` check that crates "come from crates.io, or from the `servo` organisation on GitHub". For Git sources that is enforced by the `Style` check only (section 7). Setting `unknown-git = "deny"` in `deny.toml` would make the `Dependencies` check enforce it too.

## Sources

- [1] https://github.com/servo/mozjs/blob/main/mozjs-sys/Cargo.toml — `servo/mozjs`, `mozjs-sys/Cargo.toml` on `main`, 9 December 2026 (version 153.9.0-0; the same `icu_capi` requirement as 153.8.0-0 and 153.9.0-1 on crates.io)
- [2] https://crates.io/crates/icu_capi/2.1.2/dependencies — crates.io: dependencies of `icu_capi` 2.1.2
- [3] https://crates.io/crates/boa_engine/0.22.0/dependencies — crates.io: dependencies of `boa_engine` 0.22.0; for 0.21.1, https://crates.io/crates/boa_engine/0.21.1/dependencies
- [4] https://github.com/boa-dev/boa/blob/v0.22/core/engine/Cargo.toml — Boa at `v0.22`: `core/engine/Cargo.toml` (features and dependencies); the ICU4X versions are in https://github.com/boa-dev/boa/blob/v0.22/Cargo.toml
- [5] https://crates.io/crates/temporal_rs/0.2.6/dependencies — crates.io: dependencies of `temporal_rs` 0.2.6
- [6] https://github.com/boa-dev/boa/blob/v0.22/SECURITY.md — Boa at `v0.22`: security policy
- [7] https://github.com/boa-dev/boa/issues/5704 — Boa issue 5704, opened 2 December 2026
- [8] https://github.com/boa-dev/boa/tree/v0.22/.github/workflows — Boa at `v0.22`: workflows
- [9] https://github.com/boa-dev/boa/issues/5510#issuecomment-5559886127 — Boa issue 5510, closed 6 September 2026
- [10] https://github.com/boa-dev/boa/issues/5513 — Boa issue 5513, "'Exotic' objects for DOM collections", open; the sentence quoted is in https://github.com/boa-dev/boa/issues/5513#issuecomment-5592925455
- [11] https://github.com/boa-dev/boa/pull/5598 — Boa pull request 5598, "add `JsNativeProxy` for exotic objects", open since 19 October 2026
- [12] https://github.com/boa-dev/boa/issues/5447 and https://github.com/boa-dev/boa/pull/5466 — Boa issue 5447 and pull request 5466, array buffers over embedder-owned memory
- [13] https://github.com/boa-dev/boa/issues/3442#issuecomment-1786181259 — Boa issue 3442, "Cancel/Interrupt active evaluation", open since 30 October 2023
- [14] https://github.com/boa-dev/boa/pull/5380#issuecomment-4587926930 — Boa pull request 5380, closed 31 May 2026; the other is https://github.com/boa-dev/boa/pull/5475
- [15] https://github.com/boa-dev/boa/pull/5642 and https://github.com/boa-dev/boa/pull/5650 — Boa pull requests 5642 and 5650, open
- [16] https://github.com/boa-dev/boa/issues/4821#issuecomment-3986539606 — Boa issue 4821, "Add `GcConfig` Builder / Configuration API", closed 2 March 2026; pull requests https://github.com/boa-dev/boa/pull/4822 and https://github.com/boa-dev/boa/pull/4939 were closed likewise
- [17] https://github.com/boa-dev/boa/issues/5567 — Boa issue 5567, "GC: where we are and what to do next", 10 October 2026
- [18] https://github.com/bytecodealliance/wasmtime/blob/v48.0.11/docs/stability-release.md — Wasmtime at `v48.0.11`: release process
- [19] https://github.com/bytecodealliance/wasmtime/tree/v48.0.11 — Wasmtime at `v48.0.11`: `docs/examples-pulley.md`, `docs/stability-tiers.md`, `docs/stability-wasm-proposals.md`, `crates/cranelift/src/obj.rs`, and `config.rs`, `engine.rs`, `runtime/module.rs`, `runtime/memory.rs`, `runtime/code_memory.rs` and `runtime/gc/enabled/externref.rs` under `crates/wasmtime/src/`
- [20] https://github.com/bytecodealliance/wasmtime/blob/v48.0.11/docs/security-what-is-considered-a-security-vulnerability.md — Wasmtime at `v48.0.11`: what is considered a security vulnerability (the same sentence at `v51.0.1`)
- [21] https://github.com/bytecodealliance/wasmtime/blob/v48.0.11/docs/stability-tiers.md — Wasmtime at `v48.0.11`: tiers of support
- [22] https://github.com/bytecodealliance/wasmtime/blob/v48.0.11/AGENTS.md — Wasmtime at `v48.0.11`: `AGENTS.md`
- [23] https://github.com/bytecodealliance/governance/blob/main/AI_TOOL_POLICY.md — Bytecode Alliance AI Tool Use Policy, as of commit `bc82d33`, 30 April 2026
- [24] https://github.com/boa-dev/boa/blob/v0.22/CONTRIBUTING.md — Boa at `v0.22`: contribution guide
- [25] https://github.com/boa-dev/boa/issues/5281#issuecomment-4150008137 — Boa issue 5281, closed 29 March 2026
- [26] https://github.com/boa-dev/boa/issues/5197#issuecomment-4101623762 — Boa issue 5197, closed 21 March 2026
- [27] https://github.com/boa-dev/boa/blob/v0.22/core/engine/src/context/icu.rs — Boa at `v0.22`: `core/engine/src/context/icu.rs`
- [28] https://github.com/bytecodealliance/wasmtime/blob/v48.0.11/crates/wasmtime/Cargo.toml — Wasmtime at `v48.0.11`: `crates/wasmtime/Cargo.toml` (features)
