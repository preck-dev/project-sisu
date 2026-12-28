<!-- Copyright (c) Preck.Dev

     This Source Code Form is subject to the terms of the Mozilla Public
     License, v. 2.0. If a copy of the MPL was not distributed with this
     file, You can obtain one at https://mozilla.org/MPL/2.0/. -->

# Milestone 3's check: the Boa output, its size, and what is left

- **Issue:** [#317](https://github.com/Preckster/project-sisu/issues/317), issue 23 of [milestone 3](milestone-3.md)
- **Code:** [`measure/generator_output.py`](measure/generator_output.py) (now with `--engine`), [`measure/stub_count.py`](measure/stub_count.py), [`measure/generator_features.py`](measure/generator_features.py), [`measure/names_on_boa.py`](measure/names_on_boa.py); the tests `codegen/tests/test_measure.py` and `test_boa.py` (`RealSetTests`)
- **Builds on:** every page of milestone 3: [`script-bindings-identity.md`](script-bindings-identity.md), [`script-bindings-members.md`](script-bindings-members.md), [`interface-objects.md`](interface-objects.md), [`constructors.md`](constructors.md), [`script-bindings-errors.md`](script-bindings-errors.md), [`small-members.md`](small-members.md), [`script-bindings-sequences.md`](script-bindings-sequences.md), [`unforgeable-members.md`](unforgeable-members.md), [`script-bindings-callbacks.md`](script-bindings-callbacks.md), [`script-bindings-promises.md`](script-bindings-promises.md), [`script-bindings-buffer-sources.md`](script-bindings-buffer-sources.md), [`proxies.md`](proxies.md), [`observable-arrays.md`](observable-arrays.md), [`script-bindings-iterable.md`](script-bindings-iterable.md), [`global-interfaces.md`](global-interfaces.md)
- **Date:** 18 December 2026, `dev` at `b7fd2592` (the merge of #418, the last of issues 1 to 22)

The plan's check for milestone 3 has five items ([plan](../boa-swap.md), section 5): all the WebIDL files generate with both back ends in one build; `cargo check -p servo-script-bindings --features boa` passes; the engine-independent half of the output is identical between the back ends; the generator tests pass on both back ends; the size of the Boa output is recorded. The issue adds the stub count, the two measuring scripts to run again, and a note for milestone 4. This page has the figures, the table of the check item by item (section 2), the stub count with its files (section 3), every item that is not met and why (section 7), and the items that move to milestone 4 (section 8). The milestone ends on that table.

## In brief

| Question | Answer |
| --- | --- |
| Does the milestone pass the plan's check? | **All five items, as section 2 reads them; four of them need a reading that is not the plan's literal text.** The command needs `--no-default-features`; "in one build" is one checkout and one run of the generator, not one Cargo build (a Cargo build writes the output of one back end); the "identical" half is the part that a test defines, and two files differ; and only Boa's generator tests run generated glue. The size is recorded (section 4). |
| How many WebIDL files? | **591**, not the 589 of the plan and of the issue: the merge of Servo of 16 December added `HyperlinkElementUtils.webidl` and `MathMLAnchorElement.webidl`. All 591 generate with both back ends; 571 of them write something. |
| What is the size of the Boa output? | **459,905 lines against SpiderMonkey's 834,833: 55.1%**, by the script of section 4.2 of milestone 3's document, with every optional feature kept in. In the files that the generator writes with the default features of a build: 379,430 lines (15.1 MB) against 648,705 (25.3 MB): 58.5% of the lines and 59.6% of the bytes. |
| Is it the 837,204 of section 4.2? | **No.** The same script on the checkout and the `css-properties.json` of section 4.2 gives 837,204 again, and so does `dev` before the merge of Servo. On today's `dev` it gives 834,833, because the merge of 16 December changed the WebIDL files, `Bindings.conf` and Servo's side of the generator, and Stylo wrote another `css-properties.json`. Section 4 separates them. |
| What does the crate's check cost? | **Boa: 11.8 to 12.4 s and 1.46 GiB for the crate alone** (incremental compilation off), **57 s for the whole graph from nothing** (313 crates). **SpiderMonkey: 23.0 to 23.6 s and 2.52 GiB for the crate alone, 4 min 36 s from nothing** (the engine's own glue is part of it, and the processes together reach 10.5 GiB). The crate on Boa takes **about half the time and 58% of the memory**. |
| What is the stub count? | **27, all marked `6e`**: 4 stubs, 12 notes of glue not yet written and 11 markers in the library. None is for an issue of this milestone. There is **one more stub, marked `6a`**, in the stand-in (`preck/js/src/boa/buffers.rs`), which `stub_count.py` does not read (section 3). |
| How many names does Boa lack, run again? | **413 of the 705 names** that the four scripting crates and the templates take from `js`, against 522 of 595 in section 4.3 of milestone 3's document (59% against 88%). Of the 112 names of `import.rs`, 59 are missing (34 are SpiderMonkey's own tables and hooks), against 80. |
| What does not pass? | The size of `CSSStyleProperties` (62,828 lines, not the 16,000 that section 3, item 9 of the milestone's document guessed), the size "far smaller than 840,000" (it is a little over half), the binary size of the plan's risk R9 (there is no Boa binary yet), and everything that needs `script` to build on Boa (section 8). |

## 1. What was run, and how

**The machine.** The team's build container ([`building.md`](../../building.md) has the public recipe): 8 cores, 20 GB of memory, Rust 1.99.1, Python 3.13.5 for the scripts that ran there, and the build lock held. The host is shared with other guests; the load average that the container read was 3.3 to 7.6 during the runs, so every time below carries that noise (the two runs of each pair differ by 3% to 9%). The sizes were also counted on the host, with Python 3.14, and are the same numbers.

**The commit.** `dev` at `b7fd2592`, with this branch's changes: `generator_output.py` counts either back end, and five tests that check the check (three in `test_measure.py` and two in `test_boa.py`; section 2).

The sizes come from `generator_output.py`, run on the same input for both back ends: the 591 files with every optional Cargo feature on (as section 4.2 of milestone 3's document did), and the `css-properties.json` that the Stylo of this build wrote (it adds 1,007 attributes to `CSSStyleProperties`). The times and memory come from `/usr/bin/time -v` (the elapsed time and the largest resident set of one process) and from a sample of the resident memory of all of the build user's processes every 0.3 s (the sum, which counts shared pages more than once).

```sh
# Sizes (host or container, from the root of a checkout)
python3 docs/design/boa-swap/measure/generator_output.py components/script_bindings css-properties.json --engine spidermonkey --files
python3 docs/design/boa-swap/measure/generator_output.py components/script_bindings css-properties.json --engine boa --files
python3 components/script_bindings/codegen/run.py --engine boa css-properties.json OUTDIR   # what a build writes, default features
python3 docs/design/boa-swap/measure/stub_count.py OUTDIR --files
# The check, in the build container
cargo check --locked -p servo-script-bindings --no-default-features --features boa
cargo check --locked -p servo-script-bindings
# The crate alone: CARGO_INCREMENTAL=0 and a target directory of its own, a first check of the whole graph, then
# `touch components/script_bindings/lib.rs` and the same command again (its time is put back afterwards)
```

## 2. The plan's check, item by item

The check is the last paragraph of milestone 3 in [the plan](../boa-swap.md), section 5. Each item, the issue that makes it true, and the command or figure that covers it. Every figure of this table is from this branch, in the build container unless it says "host".

| Item of the check | Issues | What covers it | Met? |
| --- | --- | --- | --- |
| All the WebIDL files generate with both back ends in one build | 1 ([#295](https://github.com/Preckster/project-sisu/issues/295)), 4 ([#298](https://github.com/Preckster/project-sisu/issues/298)) | `run.py --engine spidermonkey` and `--engine boa` write 1,822 `.rs` files each from the 591 files, in 2.6 and 3.0 s (container); `test_all_the_files_generate_and_the_shared_halves_are_equal` (`codegen/tests/test_boa.py`, the 591 files with every feature on, both back ends, in one run of the tests); both back ends are also run by Cargo, by `cargo check` of the crate with each | **Yes, as read here.** A Cargo build writes one back end's output (`build.rs` picks one, and `spidermonkey` wins when both features are on), so "in one build" is one checkout and one run of the tests. 591 files, not 589 |
| `cargo check -p servo-script-bindings --features boa` passes | 5 ([#299](https://github.com/Preckster/project-sisu/issues/299)) | `cargo check --locked -p servo-script-bindings --no-default-features --features boa`: exit 0, **0 warnings**, in the four runs of the crate alone of section 5 | **Yes, with `--no-default-features`.** The plan's command, with the default features, builds SpiderMonkey (milestone 3, section 3, item 4). The CI step is the one with the corrected command (`clippy.yml`, "Check of servo-script-bindings on Boa") |
| The engine-independent half of the output is identical between the back ends (a diff of the trait definitions is empty) | 2 ([#296](https://github.com/Preckster/project-sisu/issues/296)), 4 | `test_the_back_ends_agree` (the small set, every item found by name), and the same on the 591 files: more than 1,000 items (`...Methods` traits, enums, the fields of dictionaries, unions, the lists of interfaces and parents) with none different; and `test_the_whole_crate_files_that_are_not_the_engines_are_the_same` | **Yes, for the half that the test defines.** Two files of the whole crate are not equal and say why in the test: `DomTypes.rs` (Boa adds three traits of `js::dom` to each interface's type and has no `IteratorDerives`) and `PrototypeList.rs` (Boa adds the table of ancestors) |
| The generator tests of 4.2 pass on both back ends | 2, 7 ([#301](https://github.com/Preckster/project-sisu/issues/301)), 9 to 22 | The goldens of both back ends, `python3 -m unittest discover -s components/script_bindings/codegen/tests`: **101 tests, OK, in 68 s**. Run: `cargo test -p servo-script-bindings --no-default-features --features boa,generator-tests`: 21 unit tests and **180 generator tests passed, 1 ignored**; the same with `gc-stress`: 21 and **180 passed, 1 ignored**; with SpiderMonkey, `--features generator-tests`: 22 unit tests and the harness tests, **27 passed, 1 ignored, 0 failed** (four result lines: 22, 2, 2 and 1) | **Yes, with a limit that is not small.** At the level of text both back ends are tested on every construct. **Run, only Boa runs the generated glue** (180 tests): the test `DomTypes` of SpiderMonkey proves the harness and nothing more, because SpiderMonkey's glue is Servo's and `script` runs it |
| The size of the Boa output is recorded | 23 (this page) | Section 4 | **Yes** |

**The rest of the issue's criteria.**

| Criterion | What covers it | Met? |
| --- | --- | --- |
| The stub count is zero, except the markers `6a` and `6e`, which are listed with their files | Section 3: 27, all `6e`, and one `6a`. `test_the_milestone_ends_with_the_markers_of_later_milestones_only` fails if a stub, note or marker names an issue; `test_the_stand_in_has_one_stub_and_it_waits_for_milestone_6a` fails if the stand-in holds another stub | **Yes** |
| The size of the Boa output, by the script of section 4.2, beside SpiderMonkey's 837,204 lines | Section 4; `generator_output.py --engine boa` | **Yes, and the 837,204 does not reproduce on today's input** (section 4) |
| The time and memory of the crate's check, and of the check with the SpiderMonkey build for comparison | Section 5 | **Yes** |
| `generator_features.py` and `names_on_boa.py` run again, the number of missing names given | Section 6 | **Yes** |
| Milestone 4's check gains the items that this milestone cannot meet (a note in section 7) | Section 8, and the note in section 7 of [`milestone-3.md`](milestone-3.md) | **Yes** |

## 3. The stub count, with its files

[`measure/stub_count.py`](measure/stub_count.py) on the output of `run.py --engine boa` for the 591 files, and on the crate's own files: **27**, from 1,822 `.rs` files. It was 132 before issue 22, 98 after it, and 27 after issue 21.

| What | Count | Marker | Files |
| --- | ---: | --- | --- |
| Stubs (`js::boa_stub!`) in the generated output | 4 | `6e` | `Bindings/MessageEventBinding.rs` (2: `MessageEventInit` `new` and `to_jsobject`: its `source` is a union with `WindowProxy`), `GenericUnionTypes.rs` (2: `TryConvertToWindowProxy` of `WindowProxyOrElementOrHTMLCollection` and `WindowProxyOrMessagePortOrServiceWorker`) |
| Notes of glue not yet written (`// boa: not yet written`) | 12 | `6e` | `Bindings/WindowBinding.rs` (3: other origins, unforgeable members, the named properties object), `Bindings/LocationBinding.rs` (3: other origins, members that other origins reach, the proxy handler), `Bindings/MessageEventBinding.rs` (2: other origins, constructors), `Bindings/DissimilarOriginWindowBinding.rs` (2: other origins, unforgeable members), `Bindings/DocumentBinding.rs` (1) and `Bindings/HTMLIFrameElementBinding.rs` (1): the members that need other origins |
| Library markers (`// not yet ported: 6e`) in the crate | 11 | `6e` | `utils.rs` (6), `conversions.rs` (2), `interfaces.rs` (2), `lib.rs` (1) |
| Library stubs in the crate's own files | 0 | | |
| **Total** | **27** | all `6e` | |
| The stand-in's stub (`crate::boa_stub!` in `preck/js`) | 1 | `6a` | `preck/js/src/boa/buffers.rs`, `NewExternalArrayBuffer`: a buffer over memory that Boa does not own (WebGPU's `datablock.rs`, WebAssembly's memory). It waits for the fork's topic `foreign-buffers`, [`script-bindings-buffer-sources.md`](script-bindings-buffer-sources.md) |

`stub_count.py` reads the generated output and the crate (`script_bindings`, its `boa/`, and the test build), and not `preck/js`, so the `6a` stub is found by `grep -rn 'boa_stub!(' preck/js/src` and is not in the 27. The script was left as it is: the sum would change what the other tests assume. Nothing of the 27 or of the one waits for an issue of milestone 3, which the two tests above check.

**What the markers stand for.** `6e` is the cross-origin boundary of milestone 6e: `WindowProxy` (a type that nothing builds yet), `Window`'s named properties, the cross-origin half of `Location` and `DissimilarOriginWindow`, and the members that those need. They are the 3 interfaces of section 3, item 5 of the milestone's document, and what names them: `MessageEvent`, `Document`, `HTMLIFrameElement` and two unions. `6a` is the single stub that Boa's own array buffers cannot do.

## 4. The size of the output

**The two figures that do not agree, and why.** Section 4.2 of milestone 3's document says the output is 837,204 lines. This page gets 834,833 for SpiderMonkey, from the same script. Six runs of it, all of SpiderMonkey's back end, say where the 2,371 lines went:

| Generator and files | `css-properties.json` | Lines |
| --- | --- | ---: |
| `49b7c4fc` (section 4.2's checkout), 589 files | the older file (36,725 bytes) | **837,204** |
| the same | this build's file (36,785 bytes) | 837,470 |
| `1df7bc22` (`dev` after issues 1 to 20 and before the merge of Servo of 16 December), 589 files | the older file | **837,204** |
| the same | this build's file | 837,470 |
| the generator of `49b7c4fc` with today's 591 WebIDL files and `Bindings.conf` | this build's file | 839,937 |
| today's `dev` (`b7fd2592`), 591 files | this build's file | **834,833** |

So the figure of section 4.2 is reproduced exactly, on the old input, by the generator before and after issues 1 to 20: **those issues did not change SpiderMonkey's output by a line** (the digest check of issue 1). The older file explains 266 lines. The merge of Servo brought in two WebIDL files and changed fourteen, which adds 2,467 lines, and changed the generator on Servo's side, which takes 5,104 away (issues 21 and 22 are in that last step too, and each review checked that SpiderMonkey's digest did not move). The Boa figure is for the same input as 834,833, so the two are comparable; 837,204 is not to be set beside it.

**By output** (lines, all features, `css-properties.json` of 1,007 attributes):

| Output | SpiderMonkey | Boa | Boa as a share |
| --- | ---: | ---: | ---: |
| Generic bindings (`Bindings/`, compiled in `script_bindings`) | 778,072 | 416,908 | 53.6% |
| Concrete bindings (`ConcreteBindings/`, compiled in `script`) | 35,062 | 21,524 | 61.4% |
| `UnionTypes.rs` (the whole crate, generic) | 9,221 | 9,208 | 99.9% |
| Concrete bindings for `script_webgpu` and `script_webcrypto` | 4,270 and 3,112 | 4,252 and 3,112 | 99.6% and 100% |
| `DomTypes.rs`, `InheritTypes.rs`, `DomTypeHolder.rs`, `InterfaceTypes.rs`, `ContentEventHandlerNames.rs`, `ConcreteUnionTypes.rs`, `Globals.rs`, `InterfaceObjectMap.rs` | 3,437 | 3,437 | 100% (the same line counts; `DomTypes.rs` differs in text, section 2) |
| `PrototypeList.rs` | 788 | 1,454 | 184.5% (the table of ancestors, issue 8) |
| `RegisterBindings.rs` | 871 | 10 | 1.1% (Boa has no statics to initialise and no handlers to register) |
| **Total** | **834,833** | **459,905** | **55.1%** |

**In the files that a build writes** (the default features, with no WebGL, WebGPU, WebXR, Bluetooth or the test interfaces, measured by `run.py` in the container): SpiderMonkey 648,705 lines and 25,270,292 bytes; Boa 379,430 lines (58.5%) and 15,065,067 bytes (59.6%). Time to generate, `run.py` alone: 2.6 s and 80 MB for SpiderMonkey, 3.0 s and 64 MB for Boa. The compiled crate (`libscript_bindings.rlib`, a debug build, default features of the crate): 152.8 MB for SpiderMonkey and 112.0 MB for Boa (73%; the sizes of files, in megabytes of 10^6 bytes). The rlib of a debug build is mostly debug information and says little about the program; there is no Boa program to size (section 3).

**What the Boa back end writes, by class** (lines, per-file bindings; each class's text is counted on its own, so the sum of the classes, 455,117, is 2% above the files' 445,796):

| Class | Lines | Share | Objects | What it is |
| --- | ---: | ---: | ---: | --- |
| `CGBoaMembers` | 294,284 | 64.7% | 630 | The entry points, the tables of members, the proxies and the holders of unforgeable members, for each interface |
| `BoaConversions` | 63,824 | 14.0% | 532 | The shared types (enums, dictionaries, unions, callbacks) with Boa's conversions |
| `CGGeneric` | 37,831 | 8.3% | 23,723 | Fixed text |
| `CGBoaCreateInterfaceObjects` | 15,695 | 3.4% | 629 | The prototype and interface objects of each interface |
| `CGInterfaceTrait` | 10,006 | 2.2% | 629 | The `…Methods` traits (shared, identical to SpiderMonkey's) |
| `CGBoaWrap` | 8,344 | 1.8% | 596 | `Wrap` of each interface |
| The rest (16 classes) | 25,133 | 5.5% | | `CGDomObjectWrap` 4,690, `CGBoaConstructorEnabled` 3,735, `CGGetProtoObjectMethod` 3,708, `CGForbidDrop` 3,690, and smaller |

**What SpiderMonkey's back end writes, for comparison** (the same table, with its biggest classes): the JIT tables `CGMemberJITInfo` 229,995 (27.8%, nothing on Boa); the entry points `CGSpecializedMethod` 93,100, `…Setter` 77,048 and `…Getter` 60,269 (230,417 together, 27.8%); the property tables 102,559 (12.4%); `CGDictionary` 47,800; `CGCreateInterfaceObjectsMethod` 24,819; `CGDOMJSClass` 16,443; `CGClassConstructHook` 13,126; the trace and finalize hooks 11,500. Section 3, item 9 of the milestone's document said the output would be "a little over half of today's if nothing else is done", from the groups of section 4.2. It is 55.1%.

**`CSSStyleProperties`.** Section 3, item 9 of the milestone's document said the file was 15.9% of the per-file bindings (130,522 lines, 1,006 attributes, about 130 lines for each attribute) and that a shell of eight lines for each getter and each setter would make it about 16,000. **That figure was not reached.** The file is 62,828 lines on Boa (126,758 on SpiderMonkey with the same input), **3.9 times the guess**, 15.1% of the generic bindings (16.3% on SpiderMonkey). It is 62 lines for each of the 1,007 attributes (126 on SpiderMonkey). A getter is 9 lines; a setter is about 35 (the conversion of its argument to a `DOMString` with its `match`, the queue of custom element reactions of `[CEReactions]`, and the error of `[SetterThrows]`); the table has the rest. What would make it 16,000 is a shared function for the attributes that are all one type, which no issue of this milestone asked for. It is recorded here and not done.

## 5. Time and memory of the check

**The crate alone.** `cargo check --locked -p servo-script-bindings` with and without `--no-default-features --features boa`, after a first check of the whole graph, with `components/script_bindings/lib.rs` touched between runs (the generator is not run again: 2.6 and 3.0 s from section 4 are added to a build). `CARGO_INCREMENTAL=0` and a target directory of its own (2.4 GB), so that nothing is reused from an earlier run; two runs each:

| | Boa | SpiderMonkey | Boa as a share |
| --- | --- | --- | --- |
| Time, two runs | **11.75 s, 12.37 s** | **22.99 s, 23.59 s** | 52% (mean of each) |
| Largest resident set of one process (`rustc`) | 1.46 GiB (1,527,080 and 1,525,564 KiB) | 2.52 GiB (2,641,784 and 2,640,904 KiB) | 58% |
| Sum of the resident sets of all processes, at the peak | 1.60 GiB | 2.64 GiB | 61% |
| Warnings | 0 | 2 (unused imports in `import.rs`, section 8, item 9) | |

**With cargo's incremental compilation** (the dev profile's default; a touched file whose text did not change reuses most of the earlier work, so this is the time of a developer's second check): Boa **5.3 and 5.5 s** (1.40 GiB), SpiderMonkey **10.1 and 11.1 s** (2.44 GiB). The ratio is about the same, half.

**From nothing** (the target directory of its own, `CARGO_INCREMENTAL=0`, every crate of the graph in check mode): **Boa 57.2 s**, 313 crates checked, largest process 1.79 GiB, sum 2.54 GiB at the peak. **SpiderMonkey 4 min 36 s**, largest process 2.52 GiB, sum **10.5 GiB** at the peak (the build scripts of the engine's glue, `mozjs_sys`, run beside the other crates). The cold check of Boa is 21% of SpiderMonkey's, and most of that is the engine's own glue, not the generated code.

**The shared target directory** (a first check each, in the tree that other tickets build in, so some crates were checked already): Boa 21.5 s, SpiderMonkey 4 min 48.6 s.

**What the measurement does not say.** Boa's check compiles 380,000 to 460,000 lines of generated code in 12 seconds. A check does no code generation, and the glue is generic over `DomTypes`, so it is type-checked once and never instantiated; a build of `script` on Boa instantiates it, in milestone 4, and the time and memory of that build are the figures that matter for plan risk R9. The numbers are with the build lock held on a host that other guests share; the load average that the container read during these runs was 3.3 (first check) to 7.6 (cold checks).

## 6. `generator_features.py` and `names_on_boa.py`, run again

**`generator_features.py`** (no cargo; the same command as milestone 3, section 9): **591 files, 571 for which the generator writes something** (589 and 570 in the document of 12 December). Files that can be generated once each step is done, in the order a b c d e f g h i j: 207 (36.3%), 312 (54.6%), 368 (64.4%), 414 (72.5%), 447 (78.3%), 476 (83.4%), 487 (85.3%), 502 (87.9%), 568 (99.5%), 571 (100.0%); the same in the order a b i c d e f h g j gives 207, 312, 373, 429, 475, 508, 540. The counts of the features moved with the merge of Servo only; the 8 `[Global]` interfaces, the 6 namespaces, the 69 descriptors with a `[LegacyUnforgeable]` member of their own (66 of them not cross-origin) and the 3 interfaces with members that other origins may reach are as before.

**`names_on_boa.py`** (the probe compiled by `cargo check -p preck-js --no-default-features --features boa --example names_probe`, which exits with 101 because names do not resolve, as it must; `report` and `names`):

| | 12 December (`06876d9a`) | Now (`b7fd2592`) |
| --- | ---: | ---: |
| Names the scripting crates and the templates take from `js` | 595 | **705** |
| Resolve on Boa | 73 | **292** |
| **Missing on Boa** | **522 (88%)** | **413 (59%)** |
| Missing, by module: `rust::wrappers2` | 205 of 214 | 162 of 214 |
| `jsapi` | 190 of 206 | 165 of 206 |
| `glue` | 45 of 46 | 45 of 46 |
| `rust` | 35 of 47 | 25 of 49 |
| Names of the templates of `codegen.py`, missing | 3 of 12 | 2 of 12 |
| Names of `import.rs` (the vocabulary of generated code), missing | 80 of 112 | **59 of 112** (34 are SpiderMonkey's tables and hooks, 25 are not) |
| Names in the files of `script_bindings`, missing | 266 of 333 | 185 of 457 |
| Files of `script_bindings` that name only what exists, or nothing | 25 of 48 | 70 of 88 |
| Files of the four crates (milestone 4) that name only what exists | 700 of 1,010 | 789 of 1,051 (and 195 name nothing) |

The 705 is larger than the 595 because the library files of this milestone name more of `js` than the 48 of the first count, and because the Servo merge added files. The 185 names of `script_bindings` that are still missing are in text that the Boa build does not compile, because the check of section 2 passes. The script reads the text of the files, not what is compiled. Most are in the SpiderMonkey versions of four files that `boa/` replaces (`proxyhandler.rs` 48, `interface.rs` 40, `observablearray.rs` 31, `constructor.rs` 6), and the rest in files and items that are gated to SpiderMonkey or carry a `6e` marker (`utils.rs` 33, `conversions.rs` 16, `wrap.rs`, `init.rs`, `principals.rs`, `namespace.rs`, and smaller). The list of names that the Boa back end stubs on, `codegen/boa_missing_names.txt`, is **unchanged** by the new run (the output of `names` is the same file, a diff of 0 lines).

## 7. What is not met

Plainly, in order of weight. "Not met" is the milestone's or the plan's text and the figure, not a judgement of the work.

1. **The glue of the real interfaces compiles and has not run.** All 591 files generate, and `cargo check` passes on the 380,000 to 460,000 lines, but the generated functions of the real interfaces have never been called: the generator tests run the glue of the small set and of the 13 interfaces that the crate's own code names (180 tests on Boa), and the real `Node`, `Element` and `Window` are in `script`, which does not build on Boa before milestone 4. The check of the plan does not ask for it. It is the largest thing that milestone 3 leaves unproved, and it is milestone 4's first item (section 8).
2. **"In one build" is not literal.** One Cargo build writes the glue of one back end. The two are written by one checkout and one run of the tests and by two Cargo invocations. A single Cargo invocation that wrote both outputs would need `build.rs` to run the generator twice and the crate to take both; nothing in milestone 4 needs it.
3. **The plan's command does not work as written.** `--features boa` with the default features builds SpiderMonkey. The check is `--no-default-features --features boa` (milestone 3, section 3, item 4); the CI step has it.
4. **SpiderMonkey's tests of generated glue are only the harness.** Two engines' generator tests pass, but only Boa's run generated glue; the SpiderMonkey half runs the harness and the crate's unit tests (27 passed, 1 ignored), because SpiderMonkey's glue is Servo's own and `script` exercises it every time the browser starts.
5. **The size is not "far smaller".** 55.1% of SpiderMonkey's output, 459,905 lines, is not far smaller than 840,000 in the plan's words (section 4.2 of the plan); the milestone's own prediction, "a little over half", is what it is. The one concrete prediction that was made for a part of it, 16,000 lines for `CSSStyleProperties`, is 62,828.
6. **No figure for the plan's risk R9 beyond the check and the rlib.** The compile time and binary size of the generated code on Boa are not known: the check does not instantiate the generic glue, a debug rlib is mostly debug information, and no program of Boa exists to size before milestone 4.
7. **The markers `6a` and `6e` stay.** By design (the milestone's D11 and section 5), until their own milestones.
8. **The two files whose engine-independent text differs** (`DomTypes.rs`, `PrototypeList.rs`) are outside the half that the test compares, and the test says so. They differ for reasons that issues 8, 9 and 21 gave.
9. **`names_on_boa.py` has 413 names that Boa lacks.** It is the figure that milestone 4 starts from (section 8), not a failure of this milestone: 59% of the names, against 88%.

## 8. Milestone 4's check

The plan's check for milestone 4 is [section 5 of the plan](../boa-swap.md), and [section 7 of milestone 3's document](milestone-3.md) says it gains the concrete bindings and the markers. This is the full list of what this milestone cannot meet or leaves open, with the page that has the detail:

1. **The concrete bindings of `script` compile on Boa** (`CGConcreteBindingRoot`, `CGDomObjectWrap`, the lists of `DomTypeHolder`; `ConcreteBindings/` is 21,524 lines on Boa, 35,062 on SpiderMonkey). The test build of issue 7 stands in for it with a hand-written `DomTypes` of 13 interfaces.
2. **The markers `6a` and `6e` are removed in their milestones.** The files are in section 3: 1 for `6a`, 27 for `6e`. `stub_count.py` does not read `preck/js`, so the `6a` stub is outside its count; teaching it to is a follow-up that this page does not do.
3. **The generated glue of the real interfaces runs.** The generator tests that run glue are written for the small set; milestone 4 reuses them with the real `DomTypes` and a realm made by `script`. The pause, the bytes per node and the definition of every interface of a realm (5.8 ms and 5.0 MB for the page's realm, against the threshold of 20 ms, [`interface-objects.md`](interface-objects.md)) are repeated with the real `Window` and the real `Node` (the first item of [`milestone-2-check.md`](milestone-2-check.md), section 7).
4. **The figures of this page are repeated for `script`**: the time and memory of `cargo check` of `script` on Boa, and of the build, against the SpiderMonkey build; the size of the concrete bindings; the missing names of the four crates, from **413 of 705** (789 of the 1,051 files name only what exists, 195 name nothing, 42 miss one to five names, 25 miss more).
5. **A design decision about worlds, from the review of #316.** Every global is its own *world* (`next_global_world` gives the first `PAGE_WORLD` and the next ones 1, 2, …). That is right for workers and for isolated worlds. On the script thread a same-origin `<iframe>`'s `Window`, or the next document's `Window` after a navigation, would also be world 1, 2, …: their DOM objects keep their wrappers in the side table, so `Reflector::get_jsobject` (the page-world slot that `script` reads; 55 callers, [`milestone-2-check.md`](milestone-2-check.md)) is null for them; same-origin frames get separate wrappers of one node, where browsers share it (identity, expandos); and the counter is separate from `install_world` (in the tests, `with_page`'s realm and the first `Wrap` are both world 0). The plan's section 4.7 defines a world as an isolated world of one page. **The decision: should page `Window`s share the page world, with only isolated worlds getting a number of their own?** It is [`global-interfaces.md`](global-interfaces.md), "Known limits for milestone 4", and no code is changed for it.
6. **`function-realm`, for the orchestrator.** Issue 17's test says the topic is needed: a function that script made in a second realm and called as a callback from the first runs in, and reports its exception to, the caller's realm ([`script-bindings-callbacks.md`](script-bindings-callbacks.md)). The request is one change (`pub(crate)` to `pub` on `get_function_realm`); no topic, branch or issue of it exists in `Preckster/boa` (its issues stop at #17, and its only branch is `preck-0.22`). It shows when a second realm exists, which a same-origin frame is.
7. **`host-objects` stays at 6e.** Issue 20's test passed with a margin: a read through the proxy is 6.0 times a read of an array, against the threshold of 50 ([`proxies.md`](proxies.md)).
8. **What `script` changes**, from the pages of this milestone: `throw_dom_exception` goes to `throw_error` (`script-bindings-errors.md`); `script_runtime.rs` stops calling `trace_roots`, and the 17 callers of `as_ref_slice` change (`script-bindings-memory.md`); the places that take a pointer before `from_box` (`windowproxy.rs` and the others of [`dom-wrappers.md`](dom-wrappers.md)); `T: DomObject` bounds of generic code gain `js::dom::DomObject`; the calls of `type_id()` (`script-bindings-identity.md`); the real custom element registry, the check of the local name, upgrading an element that exists, and `is_value` ([`constructors.md`](constructors.md)); and the realm creation that calls `define_all_exposed_interfaces` ([`interface-objects.md`](interface-objects.md)).
9. **Two unused imports under SpiderMonkey** (`js::typedarray` and `CustomTrace` in `components/script_bindings/import.rs`, lines 36 and 33), reported by `cargo check -p servo-script-bindings` on its own (the six checks of the pull request pass). Left as they are: they are not this ticket's.

## 9. Where each issue landed

| Issue | Pull request | What |
| --- | --- | --- |
| 1 [#295](https://github.com/Preckster/project-sisu/issues/295) | [#319](https://github.com/Preckster/project-sisu/pull/319) | The switch for the engine, SpiderMonkey's output unchanged |
| 2 [#296](https://github.com/Preckster/project-sisu/issues/296) | [#320](https://github.com/Preckster/project-sisu/pull/320) | The generator's tests: small WebIDL files, goldens, the shared half |
| 3 [#297](https://github.com/Preckster/project-sisu/issues/297) | [#325](https://github.com/Preckster/project-sisu/pull/325) | A `JSContext` for a native function of Boa |
| 4 [#298](https://github.com/Preckster/project-sisu/issues/298) | [#323](https://github.com/Preckster/project-sisu/pull/323) | The Boa back end, with stubs |
| 5 [#299](https://github.com/Preckster/project-sisu/issues/299) | [#327](https://github.com/Preckster/project-sisu/pull/327) | The crate builds with `--no-default-features --features boa` |
| 6 [#300](https://github.com/Preckster/project-sisu/issues/300) | [#342](https://github.com/Preckster/project-sisu/pull/342) | The memory files over `js::dom` |
| 7 [#301](https://github.com/Preckster/project-sisu/issues/301) | [#336](https://github.com/Preckster/project-sisu/pull/336) | The test build that runs generated glue |
| 8 [#302](https://github.com/Preckster/project-sisu/issues/302) | [#343](https://github.com/Preckster/project-sisu/pull/343) | Identity: prototype ids, `Inherits`, `derives` |
| 9 [#303](https://github.com/Preckster/project-sisu/issues/303) | [#347](https://github.com/Preckster/project-sisu/pull/347) | Step a: attributes and operations |
| 10 [#304](https://github.com/Preckster/project-sisu/issues/304) | [#369](https://github.com/Preckster/project-sisu/pull/369) | Step a: interface objects |
| 11 [#305](https://github.com/Preckster/project-sisu/issues/305) | [#370](https://github.com/Preckster/project-sisu/pull/370) | Step a: constructors |
| 12 [#306](https://github.com/Preckster/project-sisu/issues/306) | [#359](https://github.com/Preckster/project-sisu/pull/359) | Step a: errors, overloads, optional arguments, enums |
| 13 [#307](https://github.com/Preckster/project-sisu/issues/307) | [#394](https://github.com/Preckster/project-sisu/pull/394) | Step a: the small members |
| 14 [#308](https://github.com/Preckster/project-sisu/issues/308) | [#363](https://github.com/Preckster/project-sisu/pull/363) | Step b: dictionaries |
| 15 [#309](https://github.com/Preckster/project-sisu/issues/309) | [#381](https://github.com/Preckster/project-sisu/pull/381) | Step b: sequences, records, `any`, `object`, unions |
| 16 [#310](https://github.com/Preckster/project-sisu/issues/310) | [#382](https://github.com/Preckster/project-sisu/pull/382) | Step i: `[LegacyUnforgeable]` on ordinary interfaces |
| 17 [#311](https://github.com/Preckster/project-sisu/issues/311) | [#392](https://github.com/Preckster/project-sisu/pull/392) | Step c: callbacks |
| 18 [#312](https://github.com/Preckster/project-sisu/issues/312) | [#368](https://github.com/Preckster/project-sisu/pull/368) | Step d: promises |
| 19 [#313](https://github.com/Preckster/project-sisu/issues/313) | [#387](https://github.com/Preckster/project-sisu/pull/387) | Step e: buffer sources |
| 20 [#314](https://github.com/Preckster/project-sisu/issues/314) | [#385](https://github.com/Preckster/project-sisu/pull/385), [#390](https://github.com/Preckster/project-sisu/pull/390) | Step f: indexed and named properties; observable arrays |
| 21 [#315](https://github.com/Preckster/project-sisu/issues/315) | [#418](https://github.com/Preckster/project-sisu/pull/418) | Step h: iterable, maplike, setlike |
| 22 [#316](https://github.com/Preckster/project-sisu/issues/316) | [#410](https://github.com/Preckster/project-sisu/pull/410) | Step g: global interfaces and namespaces |

## 10. What was not measured

- The real `Window`, `Node`, `Element` (milestone 4), and any page.
- The binary size of a program on Boa, and the time of a build of `script` on Boa (section 5, section 7 item 6).
- A check on Windows, on a 32-bit target, or under another Rust than 1.99.1.
- An idle machine: the host is shared, and the figures carry that.
- What the 62 lines of an attribute of `CSSStyleProperties` would become with a shared function (section 4); it was not tried.

## 11. How to repeat it

```sh
# On the host, from the root of a checkout (the Python tests; about a minute and a quarter):
python3 -m unittest discover -s components/script_bindings/codegen/tests
python3 docs/design/boa-swap/measure/generator_features.py components/script_bindings
python3 docs/design/boa-swap/measure/generator_output.py components/script_bindings css-properties.json --engine boa --files
# In the build container, as /root/browser/build-environment.md describes (the commands are those of section 1):
cargo check --locked -p servo-script-bindings --no-default-features --features boa
cargo test --locked -p servo-script-bindings --no-default-features --features boa,generator-tests
cargo test --locked -p servo-script-bindings --no-default-features --features boa,generator-tests,gc-stress
cargo test --locked -p servo-script-bindings --no-default-features --features spidermonkey,generator-tests
# The names, as section 9 of milestone 3's document gives them (probe, cargo check, report, names).
```
