<!-- Copyright (c) Preck.Dev

     This Source Code Form is subject to the terms of the Mozilla Public
     License, v. 2.0. If a copy of the MPL was not distributed with this
     file, You can obtain one at https://mozilla.org/MPL/2.0/. -->

# Boa's changes since version 0.22.0, one by one

- **Issue:** [#2501](https://github.com/preck-dev/project-sisu/issues/2501).
- **State, 31 December 2026:** Boa's `main` at a6e74f1bf, 169 changes after 0.22.0 (337a3668a, 28 August), where our fork began.

**In short.** Of the 169, 56 mend or add something that our fork had already, 22 are taken over, 6 can come later, and 85 do not concern us. New changes are looked through every eight hours, together with Servo's.

**In the browser:** all 22 that are taken. 20 came with the pin 521cef21 (Preckster/boa 226 to 230), the two of the topic `string-edges` (a93e0b3ff and ca3d7431a, Preckster/boa 231) with the pin 40cda3f7.

## How they were judged

- 90 small scripts for 85 of the changes ran on our engine with the optimiser on, and on Boa's `main`. Those without a script are dependencies, documents, tools, parts of Boa that the browser does not use, and changes that no script can see; they were read.
- 24 changes had a script that gave a wrong result here. 21 of them are mends, and they are taken. The other three are new features.
- One more was taken after reading: text pieces without a character (ca3d7431a).
- With all 22 only the scripts of the three new features still fail.

"Ours has it" names the topic in the fork's list, `PRECK.md`. A taken change keeps its author, and the row of its topic names Boa's commit.

**One mend of ours goes further than Boa's.** After ab2812bec, `({a, ...o.rest} = {a: 1, b: 2})` leaves `a` in `o.rest`, because `ObjectPattern::has_rest` does not count a rest that goes to a property. Our topic `compiled-results` counts it.

## Test262

With the optimiser: 45,176 passed before (9a01d432) and 45,193 after (521cef21, with the topics `collections-while-walked`, `pending-state`, `bigint-widths`, `built-in-results` and `compiled-results`). None was lost, and nothing panicked.

## Speed

| Boa's change | Here |
| --- | --- |
| `x \| 0` as one instruction (86cb604f5) | not taken now. Ours loads the 0 first; tried in our form (`BitOrInt`), each `x \| 0` takes 10 instructions of the processor more than a plain `x`, in place of 41 (small loop, whole number or fraction alike). At position 57 that is 0.7 % of the script thread's instructions at the very most (21.7 million of 1,371 million steps are a `\|`), at 26 there are fewer. Worth its 20 lines when an instruction is added anyway |
| Iterators without a call (c0691c472) | `direct-iteration` also makes no result object |
| Compiled regular expressions are shared, and `split` goes through the text once (a27090066) | `regexp-copies` shares them between literals too, and `sticky-in-place` tries only one position for every sticky expression, not only in `split` |
| Names are looked up in a set (02413002a) | `name-lists` does it from the 17th name on, in the scope analysis too |
| A property descriptor of 24 bytes in place of 40 (1c074eb14) | not here; it matters only to arrays with holes, and touches 29 files |

## A newer base for the fork

It can move, but not now. A trial merge of Boa's `main` into `preck-0.22` (020c4cc2) stops at 396 places in 124 files, 352 of them in 116 files of `core/`, and at ten workflow files that we have deleted. The fork has 638 commits of its own. Many places are the same feature built twice (`using`, the `Intl` parts, base64, the shared regular expressions, the caches of prototypes), so each needs a choice, and Test262 and the replays all over again. Boa has also moved its instructions to a file of their own (07f8b9919), which gets in the way of every later change that we take. What a newer base would bring today is the 6 changes marked "later". So mends are taken one by one, and the question comes back when Boa publishes its next version or has something large that we need.

## The list

| Boa's commit | Boa's title | Here | Why, or our topic |
| --- | --- | --- | --- |
| 305585a03 | chore: use Trusted publishing for boa_wasm | not for us | publishing of Boa's packages |
| 6767cf13b | chore(deps): bump the ci-dependencies group with 2 updates | not for us | dependencies of Boa's workflows |
| 5c668e06e | feat: implement Intl.NumberFormat.formatToParts | ours has it | `intl-number-style` has `formatToParts` of numbers |
| fe10d142a | feat(engine): add WeakJsObject weak reference type | not for us | a public weak handle for embedders; ours stand on `WeakGc` (`preck/js/src/boa/dom/weak.rs`) |
| cc7b25b74 | feat: Implement proposal-arraybuffer-base64 | ours has it | `uint8array-base64` |
| 7fc28e266 | Add test for response constructor with body and status | not for us | a test of `boa_runtime`, which we do not use |
| 9e6f19373 | feat: implement Intl.DTF's formatToParts and formatRange | ours has it | `intl-date-time-parts` |
| 147ba8b34 | fix: pass previousRealm to AsyncGeneratorCompleteStep in AsyncGeneratorYield | not for us | the same object by reading: a `yield` there always waits first, so the realm before it is the generator's own |
| ea9c97353 | fix(fetch): reject Request body for GET and HEAD methods | not for us | `fetch` of `boa_runtime`, which we do not use |
| 02413002a | perf: use FxHashSet for O(1) name lookups in declaration instantiation | ours has it | `name-lists` does the same with a set from the 17th name on |
| b2c260efa | fix( /remaining): convert panics to EngineError::Panic using js_expect | not for us | turns assertions into engine errors; no script is known that reaches one |
| 84ff708d4 | bench: lazily initialize script benchmarks | not for us | Boa's benchmarks |
| 598d1841b | fix(ast): quote non-identifier object property keys in interned output | not for us | how a syntax tree is printed; the engine does not read it |
| 8cd512cc2 | fix(vm): make loop iteration limit consistent across loop kinds | not for us | the limit on turns of a loop, which only our measuring tool sets |
| 9f5521bd7 | feat(engine): include the value type in "not a constructor" errors | not for us | the text of an error message |
| 86cb604f5 | feat(compiler): Generate optimized code for `ToInt32` code patterns | later | `x \| 0` as one instruction; ours loads the 0 first (see "Speed") |
| b518d3a18 | chore: simplify ListFormat.formatToParts implementation | not for us | tidying in `ListFormat` |
| 10ef23505 | feat: implement Iterator.zip and Iterator.zipKeyed | later | `Iterator.zip`, a new feature |
| e3b0085e9 | chore: refresh boa_tester with new ES17 features | not for us | Boa's Test262 runner |
| c0691c472 | Implement RISC-style opcodes for iterator operations | ours has it | `direct-iteration` goes further (see "Speed") |
| 8a506c883 | add URLSearchParams support | not for us | `URLSearchParams` of `boa_runtime`, which we do not use |
| a32fae69b | fix: resolve failing tests from iterator.zip | later | belongs to `Iterator.zip` |
| 7864e10b3 | fix(fetch): handle BufferSource bodies in Response | not for us | `fetch` of `boa_runtime`, which we do not use |
| 866566946 | Add `json()`, `text()` and other missing methods to `JsRequest` | not for us | `fetch` of `boa_runtime`, which we do not use |
| 665f03924 | feat(engine): implement Iterator.prototype.join proposal | later | `Iterator.prototype.join`, a proposal |
| 4b6118344 | chore(deps): bump crate-ci/typos from 1.49.0 to 1.50.1 in the ci-dependencies group | not for us | dependencies of Boa's workflows |
| 257bc301a | fix(engine): return null from IsHTMLDDA \[\[Call\]\] per Annex B §B.3.6.1 | not for us | an object for tests; the browser has its own `document.all` |
| 8c7719e9e | chore(deps): bump the rust-dependencies group with 7 updates | not for us | dependencies |
| 69388e59f | chore(deps): bump the ci-dependencies group with 2 updates | not for us | dependencies of Boa's workflows |
| 5c699c06a | chore(deps): bump rstest from 0.26.1 to 0.27.0 | not for us | dependencies of tests |
| 5cee37eba | fix(engine): correct WithBaseObject and HasBinding semantics for with calls | taken | `compiled-results` |
| 970ea933e | fix(engine): keep pending return value in a dedicated slot across finally | ours has it | `random-programs` |
| a93e0b3ff | fix(string): reject signed Infinity and non-decimal literals in StringToNumber | taken | `string-edges` |
| 3046147f3 | chore(deps): migrate jemallocator -> tikv-jemallocator | not for us | the allocator of Boa's benchmarks and command line |
| f9ad3d83f | chore(deps): bump the rust-dependencies group with 5 updates | not for us | dependencies |
| 39cd11214 | chore(deps): bump the ci-dependencies group with 3 updates | not for us | dependencies of Boa's workflows |
| af990bc97 | fix: Rust 1.99.0 clippy lints | not for us | lints |
| 31e9d55c9 | fix(engine): return the callback's promise from Promise.try when it can | taken | `built-in-results` |
| ef40c6328 | fix(engine): reject Iterator take/drop limits above 2^53 - 1 | taken | `built-in-results` |
| 84a440bfb | fix(fetch): preserve absent request bodies | not for us | `fetch` of `boa_runtime`, which we do not use |
| b591dd9ca | Fix/i32 min rem overflow (minor) | ours has it | `typed-elements` |
| 3a3177f9b | chore(deps): bump the rust-dependencies group across 1 directory with 11 updates | not for us | dependencies |
| 16b0deabb | chore(deps): bump the ci-dependencies group across 1 directory with 3 updates | not for us | dependencies of Boa's workflows |
| 53d8a0722 | chore(deps): bump the ci-dependencies group with 3 updates | not for us | dependencies of Boa's workflows |
| 64be2e138 | Replace asm!() with __jcvt() on AArch64 for f64 → i32 conversion | not for us | the same conversion on ARM, written with a function of Rust's library |
| 63a67e61a | fix(engine): accept lone surrogate escapes in JSON.parse | ours has it | `json-parse-direct` |
| 4faa8eb2a | fix(engine): preserve map and set iterator indices after clear | taken | `collections-while-walked`, with a count in place of empty entries |
| 1c074eb14 | Add completed `PropertyDescriptor` type | later | a smaller property descriptor (24 bytes for 40) in arrays with holes; touches 29 files |
| f0789a20d | Fix Function constructor scope analysis in strict contexts | ours has it | `made-strictness` |
| e33a54f6a | fix(regexp): enable Unicode matching for the v flag | ours has it | `regexp-v-flag` |
| 3409ea98d | chore(deps): bump the ci-dependencies group with 2 updates | not for us | dependencies of Boa's workflows |
| 9fcf5f55a | chore(deps): bump the rust-dependencies group with 5 updates | not for us | dependencies |
| 9871775a4 | Bump MSRV to 1.95 | not for us | the oldest Rust that Boa supports |
| 36b1fc884 | chore(deps): bump rstest from 0.27.0 to 0.28.0 | not for us | dependencies of tests |
| 41a2c2897 | chore(deps): bump rustyline from 18.0.1 to 19.0.0 | not for us | dependency of Boa's command line |
| 929709e61 | chore(deps): bump the rust-dependencies group with 2 updates | not for us | dependencies |
| 64c209f1b | chore(deps): bump the ci-dependencies group with 3 updates | not for us | dependencies of Boa's workflows |
| 329e89748 | chore(deps): bump the rust-dependencies group with 6 updates | not for us | dependencies |
| 5a6281f75 | Bump non-ICU4X dependencies to their latest versions | not for us | dependencies |
| 990c98367 | chore(deps): bump the ci-dependencies group across 1 directory with 3 updates | not for us | dependencies of Boa's workflows |
| bfaa15a7d | Add initial C FFI bindings and error inspection | not for us | an interface for C, which we do not use |
| bea404d17 | Fix var initialization when it redeclares a parameter with an initializer | ours has it | `eval-arguments` |
| a902642b5 | chore(deps): bump the rust-dependencies group and fix clippy lints for rustc 1.100.0 | not for us | dependencies and lints |
| 6801ee246 | Add support for duplicate named capturing groups in regex | not for us | 0.22.0 can do it already; the change only switches Boa's tests of it on |
| 2d8a534c6 | refactor: extract type-check boilerplate into a single `require_internal_slot!` macro | not for us | tidying of the checks of `this` |
| 60b5d70c3 | chore(deps): bump the rust-dependencies group across 1 directory with 9 updates | not for us | dependencies |
| 084bd9e58 | chore(deps): bump the ci-dependencies group across 1 directory with 5 updates | not for us | dependencies of Boa's workflows |
| 412df3b82 | Check prototype chain for out-of-range string primitive indices | taken | `built-in-results` |
| ffc1976cb | Wrap the result of Map.groupBy in Map so it has the Map internal slot | not for us | mends what an earlier one of these changes (2d8a534c6) broke; 0.22.0 is right |
| bf9be334f | feat(gc): add opt-in GC statistics behind a `gc-stats` feature | not for us | counters of the collector; ours are in `collector-control` |
| 24b0edb72 | Fix generator function constructor prototype chains | taken | `built-in-results` |
| f98bd93c7 | Invalidate inline cache entries when the prototype's shape changes | ours has it | `prototype-caches` |
| 4c56bfec2 | Update serde_json to 1.0.157 for RUSTSEC-2026-0649 and RUSTSEC-2026-0650 | not for us | `serde_json` for two advisories; the browser's lock file has 1.0.157 already |
| 45da3617d | chore(deps): bump rstest from 0.28.0 to 0.29.1 | not for us | dependencies of tests |
| deae74b76 | chore(deps): bump mimalloc-safe from 0.1.71 to 0.2.1 | not for us | dependency of Boa's command line |
| 830656431 | chore(deps): bump walkdir from 2.5.1 to 3.1.0 | not for us | dependencies of tools |
| 509377cb6 | fix(engine): delete a parenthesized optional chain | taken | `compiled-results` |
| bc3bc241d | fix: return NaN for exponentiation with NaN exponent | ours has it | `operator-faults` |
| ab2812bec | Fix object rest after nested destructuring | taken | `compiled-results` |
| 732b01362 | fix(engine): throw ReferenceError when assigning to let binding in TDZ | ours has it | `early-writes`; ours also covers the head of a `for`-`of`, where Boa still has the fault |
| a16783b10 | fix(engine): check iterator completion before requesting rest values | ours has it | `iterator-faults` |
| 2270f7d84 | fix(parser): support async arrow functions in default exports | ours has it | `right-scripts-2` |
| ddee16f3b | complete unit tests for bytecode args | not for us | tests of the byte code's operands |
| b773ea3f2 | Apply new lints from rustc 1.101.0 | not for us | lints |
| 3d65a46fd | Fix register forwarding when the right operand mutates the left local | ours has it | `binary-operand-order` |
| a1d1cdaa4 | chore(deps): bump the ci-dependencies group across 1 directory with 2 updates | not for us | dependencies of Boa's workflows |
| 466aa8162 | chore(deps): bump the rust-dependencies group across 1 directory with 13 updates | not for us | dependencies |
| 7dfce1912 | Implement core disposal logic for explicit resource management | ours has it | `using-placement`, `using-in-for` and `using-bodies` |
| 9e6c0fc49 | feat(wintertc): migrate abort, encoding and url from boa_runtime | not for us | moves parts of `boa_runtime`, which we do not use |
| d17f63e32 | Fix: regexp source escaped slash | ours has it | `regexp-source` |
| 7e8118151 | fix(parser): reject a comma after an object rest element in assignment patterns | ours has it | `early-errors` |
| 2666542f1 | fix(bytecompiler): preserve numeric values in local postfix updates | ours has it | `random-programs` |
| a27090066 | perf(regexp): share compiled regex and add fast path for RegExp.prototype\[@@split\] | ours has it | `regexp-copies` and `sticky-in-place` (see "Speed") |
| e74b64e32 | docs(engine): add rustdoc examples for JsSet | not for us | documentation |
| fc1d64abd | fix(engine): don't skip Set elements when `has` mutates the receiver | taken | `collections-while-walked` |
| 799270553 | Make RegExp replace step by code point under the v flag | ours has it | `regexp-unicode-sets` |
| 79acc9551 | fix(parser): reject missing commas in destructuring binding patterns | ours has it | `early-errors` |
| e54279f53 | fix(engine): isolate direct eval bindings per function invocation | ours has it | `eval-vars` |
| 2fa57cc15 | fix(intl): preserve numeric years in DateTimeFormat | ours has it | `intl-numeric-date` |
| 17729905b | fix(runtime): track response URL list and redirect status in fetch | not for us | `fetch` of `boa_runtime`, which we do not use |
| 09ef89800 | fix(runtime): preserve Fetch header byte strings | not for us | `fetch` of `boa_runtime`, which we do not use |
| f01259edb | fix(value): prevent saturation in ToInt8/ToUint8/ToInt16/ToUint16 for… | ours has it | `typed-elements` |
| f8328e519 | Restore correct downcast on boa_class macro | not for us | a macro for classes of an embedder, which we do not use |
| f90959723 | fix(bytecompiler): continue to an outer label of a multi-labelled loop | ours has it | `random-programs` |
| 809e43e36 | fix(engine): bound JSON.stringify and to_json nesting by the recursion limit | ours has it | `stack-depth` |
| 873784ff1 | fix:stack-overflow due to unbounded recursion in structuredClone() | not for us | `structuredClone` of `boa_runtime`; ours limits its depth already |
| cb469614a | Fix: unbounded native recursion in Array.prototype.flat() | ours has it | `native-depth` |
| 7ad51b740 | Forward `nth` and `size_hint` on `JsStr` windows iterator | ours has it | `index-of-start` |
| 4c2a791ee | Return `Option&lt;BindingKind>` from `ByteCompiler::get_binding` | not for us | tidying in the compiler |
| cec7a6054 | Feat!: Box large function expression variants | ours has it | `small-nodes` |
| 0e30b76c2 | Add eval and try_native to the C FFI | not for us | an interface for C, which we do not use |
| ba8607f7e | Fix Number.prototype.toPrecision for subnormal values | taken | `built-in-results` |
| 07f8b9919 | refactor(vm): separate bytecode definitions from opcode execution | not for us | moves the list of instructions to another file; it would only make later changes harder to take |
| 1b5b59139 | fix(ast): give nested arrow functions the `this` of their enclosing function | ours has it | `arrow-this` |
| 50dc741b4 | fix(object): key prototype transitions by address to break the strong… | ours has it | `prototype-transitions` |
| a900bc93e | Fix the common.rs link in the fuzz README | not for us | documentation |
| 9278e99e9 | [DOCS] Refresh README REPL demo | not for us | documentation |
| 6981fa459 | [BENCH] Add call opcode microbenchmarks | not for us | Boa's benchmarks |
| d751da08d | fix: invalidate unique shape when property attributes change in place | ours has it | `prototype-caches` |
| 698bafbd6 | fix(console): preserve non-string first arguments | not for us | `console` of `boa_runtime`, which we do not use |
| 8d375f5c2 | fix: use CreateDataPropertyOrThrow for iterator spread into arrays | taken | `compiled-results` |
| 5b8371266 | fix: handle zero BigInt with large shift amounts | taken | `bigint-widths` |
| add1e2579 | fix: respect Proxy getPrototypeOf trap in for-in iteration | ours has it | `for-in-proxy` |
| 7883ae966 | Apply the buffer size limit when ArrayBuffer transfer grows the buffer | ours has it | `array-buffer-transfer` |
| ee1083928 | Use the epoch offset for local time outside the platform's supported date range | not for us | the browser gives Boa the time zone itself and never asks the system |
| a458a82e8 | Use the class prototype as the home object of instance fields and private accessors | ours has it | `field-super` and `private-super` |
| 73637e27c | Keep the pending return value while looking up an iterator's return method | taken | `pending-state` |
| 6a6639347 | Analyze the scopes of computed class method keys | ours has it | `parameter-expressions` and `right-scripts-2` |
| 04d433da1 | Implement multiple bug fixes and performance improvements | taken | its part about the active function: `pending-state`; the rest is in `derived-return`, `super-write`, `prototype-caches` and `lean-calls` |
| 667512187 | fix(cli): Return a nonzero exit status on flowgraph errors | not for us | Boa's command line |
| ca3d7431a | fix(string): avoid dangling pointer on empty slice | taken | `string-edges` |
| 3868c3bd9 | Typo in --flowgraph-direction default: "top-top-bottom" should be "top-to-bottom" | not for us | Boa's command line |
| 835daa93e | fix(typed_array): skip undefined elements in toLocaleString after the buffer is detached | taken | `built-in-results` |
| 49e51211f | fix(engine): don't panic when a sort comparator is inconsistent | ours has it | `interrupt` brought a sort of its own that bears any comparison |
| dbece8183 | fix(parser): reject duplicate lexical names in function bodies | ours has it | `early-errors` |
| 93980ffad | Throw a ReferenceError at runtime for call assignment targets | ours has it | `older-cases` |
| 84248584c | fix(parser): accept boolean and null names in named imports and re-exports | ours has it | `export-names` |
| b2ea50ea0 | fix(parser): accept module export names in namespace re-exports | ours has it | `export-names` |
| f2f49a29e | fix(engine): cap the number of errors JsError::try_native converts | not for us | a conversion of errors for embedders, which we do not call |
| 622e9b0a7 | fix(wintertc): remove unsound mutation through shared Arc in JsValueStore | not for us | `boa_wintertc`, which we do not use |
| 92c2b3787 | fix(intl): return a fresh object from DateTimeFormat.resolvedOptions() | taken | `built-in-results` |
| 6bdfc35a2 | fix(string): keep unpaired surrogates in String.prototype.normalize | taken | `built-in-results` |
| 6a5cfbbff | docs(cli): fix help text for --trace flag | not for us | Boa's command line |
| b3347cf92 | fix(engine): avoid eager 2^bits allocation in BigInt.asIntN and asUintN | taken | `bigint-widths`, written anew |
| 9ca33c735 | chore(small_btree): add license files | not for us | only licence files, of a package that `boa_engine` uses; ours come from the fork's root through `about.toml` |
| c65cdfdf5 | Support Error objects in structuredClone and postMessage | not for us | `structuredClone` of `boa_runtime`; ours clones errors already |
| bf9b6cfc8 | feat: add Symbol.dispose and Symbol.asyncDispose to iterator prototypes | later | `Symbol.dispose` of iterators, a new feature |
| 32e1e9909 | fix(engine): throw when a static class field cannot be defined | taken | `compiled-results` |
| edc5add4e | fix(parser): treat a string literal 'constructor' as the class constructor | ours has it | `early-errors` |
| c0fd45ed4 | docs(engine): fix dead spec and MDN links | not for us | documentation |
| b49c754ec | fix(parser): allow non-reserved keywords as class expression names | ours has it | `right-scripts-2` |
| 4024d13ee | fix(date): parse fractional seconds with variable precision | ours has it | `date-forms` |
| b7761a4e6 | fix(engine): reject numeric separators in BigInt strings | taken | `bigint-widths`: the sign behind `0x`; the separators our fork refused already |
| f4b318953 | fix(parser): reject rest parameters in class setters | ours has it | `early-errors` |
| 814db1444 | fix(wintertc): enforce max_buffer_size when deserializing ArrayBuffer | not for us | `boa_wintertc`, which we do not use |
| 56265ba2e | fix(wintertc): throw an InvalidCharacterError Error object from atob and btoa | not for us | `atob` and `btoa` of `boa_wintertc`, which we do not use |
| 2d3b94322 | fix(intl): preserve group parts in NumberFormat.formatToParts | ours has it | `intl-number-style` |
| 16b33c31a | docs(cli): fix copy-pasted doc comments in debug helpers | not for us | documentation |
| 1370cb5bb | docs: remove outdated yarn serve and RLS references in CONTRIBUTING.md | not for us | documentation |
| 571a308e6 | fix(engine): stop Atomics operations panicking when the buffer shrinks | ours has it | `atomics-revalidate` |
| a27f8d021 | fix(parser): add missing early errors for optional chains | ours has it | `early-errors` |
| 9469b004c | fix: ensure JsValue equality and hashing consistency | not for us | no difference for a script: a value has only one `NaN`, and `1` and `1.0` are equal already |
| 19f638996 | fix(engine): preserve value semantics in logical constant folding | ours has it | `fold-parentheses` |
| 868f9dd6f | feat(bench): add v8-bench script to run each V8 suite on its own | not for us | Boa's benchmarks |
| 9ecb81090 | fix(parser): reject outer yield and await in class field initializers | ours has it | `right-scripts-2` |
| 13dd3e1e1 | fix(intl): honor DateTimeFormat hour cycle options | ours has it | `intl-date-time-options` |
| d9f66959c | Correctly close iterators inside for-of loops when generators return or throw | ours has it | `loop-close`; the value of a pending `return` came with `pending-state` |
| 88087e2fe | refactor(tester): extract the Test262 parser into a reusable crate | not for us | Boa's Test262 runner |
| a6e74f1bf | fix(parser): reject parameters in private class getters | ours has it | `early-errors` |
