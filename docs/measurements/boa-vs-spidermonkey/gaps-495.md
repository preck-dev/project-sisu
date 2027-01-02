<!-- Copyright (c) Preck.Dev

     This Source Code Form is subject to the terms of the Mozilla Public
     License, v. 2.0. If a copy of the MPL was not distributed with this
     file, You can obtain one at https://mozilla.org/MPL/2.0/. -->

# The scripts that fail on Boa alone, grouped by cause (issue #495)

Issue #495 takes the scripts of the target sites that run to the end on SpiderMonkey, with and without compilers, and not on Boa ("Boa gaps", section 1 of [the report](../boa-vs-spidermonkey.md): 46 scripts on 32 sites), and fixes what can be fixed. This file groups them by cause, before and after. The messages are those of the engine (`errors.py` prints them); names of a page's own variables are left out.

## How it was made

The 32 sites of the report's list were recorded again on 21 December 2026 (`record_sites.py`) and every script was run once on Boa, on SpiderMonkey with compilers and on SpiderMonkey without (`run_matrix.py`, `--runs 1`), as in section 11. Pages change between two loads (the scripts an ad network or a tag manager serves are not the same), so this recording is not the one of the report script for script: it has **27 steps on 15 of the 32 sites** that are `ok` on both SpiderMonkey configurations and not on Boa (the 46 of the report on 32 sites are not reproduced one by one), and these 27 are what is counted below. A step is a script, or the `after` step of a site, which runs after the scripts. The scripts were deleted afterwards.

Then Boa was changed (four topics of the fork, pull request [Preckster/boa#20](https://github.com/Preckster/boa/pull/20)) and the same 32 sites were run on Boa again, with the same scripts, on the same day.

On 22 December 2026 sites 99 and 169 were recorded once more, for issue [#518](https://github.com/Preckster/project-sisu/issues/518) (topic `sloppy-caller` of the fork, pull request [Preckster/boa#28](https://github.com/Preckster/boa/pull/28)), and run in the same way on Boa with that topic: every script and `after` step of the two sites that is `ok` on both SpiderMonkey configurations is `ok` on Boa. The last column of [the steps](#each-step) and of the causes counts that run for the three steps that were left. A script's number is that of its own recording, so the script that reads `arguments.callee.caller` is 99 / 111 in the new one, and the new scripts at 169 / 034 and 035 cannot be shown to be the old ones. The new scripts are not kept in the repository.

With that topic `caller` of a function that is not strict was `null` also while the function was running, where SpiderMonkey has the calling function, so what the script of site 99 does with the value (call it again from a timer) would still have failed. Issue [#617](https://github.com/preck-dev/project-sisu/issues/617) (pull request [Preckster/boa#250](https://github.com/Preckster/boa/pull/250)) added the running caller. The script was not run again for it.

## By cause

| Cause | Steps before | Steps after | What happened |
| --- | ---: | ---: | --- |
| The limit on recursive calls ends the script with an error that script cannot catch (`RuntimeLimitError: reached the maximum number of recursive calls on this execution`) | 13 | 0 | The scripts catch the error: a promise polyfill whose microtask goes through the page's `queueMicrotask`, which goes through the polyfill again, recurses until the engine stops it and takes the error with its own `try`. SpiderMonkey throws a `RangeError` there, which `catch` takes; Boa ended the script. Fixed: topic `recursion-range-error`, both limits (calls and stack size) throw `RangeError: Maximum call stack size exceeded`. |
| `TypeError: cannot convert 'null' or 'undefined' to object` | 3 | 0 | An arrow function nested in an arrow function read the wrong `this` (025/006: topic `arrow-this`, or `recursion-range-error`, which was in the same run; not told apart), and a virtual machine in an interpreter loop took another path from its first call because `a + (a = 5)` and `a + I[++a]` evaluated the left operand late (095/006 and 095/007: topic `binary-operand-order`). |
| `TypeError: not a callable function` | 2 | 0 | 095/010 is the same operand order as above and runs now. 169/035 is in the page of 169/019, which stopped at `Intl`; `Intl` runs now (#516), and the step ran in the recording of 22 December. |
| `RangeError: bad length for array` | 1 | 0 | The inline cache of the instruction that sets a property by name cached `a.length = n` and then skipped the truncation of the elements, so `a[n] = x` at the same place later left the array too short (175/032). Fixed: topic `array-length-cache`. |
| `ReferenceError: Intl is not defined` | 6 | 0 | Fixed by issue [#516](https://github.com/Preckster/project-sisu/issues/516) (pull request #521): Boa's `Intl` is on, on the ICU4X line that SpiderMonkey pins (decision record 0003, section 10). The six scripts were deleted after the recording, so these rows say "ok" because the calls that each of them makes (`getCanonicalLocales`, `ListFormat`, `DateTimeFormat`, `NumberFormat`, `PluralRules`, the name `Intl`) run to the end on Boa with SpiderMonkey's answers in `preck/js-check/tests/intl.rs`, not because the scripts were run again. |
| A name that the page's own loader defines is not defined | 1 | 0 | 169/034: in the page of 169/019, which stopped at `Intl`; its cause is thought to be that, and was not verified on the old script; `Intl` runs now (#516), and the step ran in the recording of 22 December. |
| `TypeError: 'caller', 'callee', and 'arguments' properties may not be accessed on strict mode functions or the arguments objects for calls to them` | 1 | 0 | A function that is not strict reads `arguments.callee.caller`; Boa's accessor on `Function.prototype` threw. Fixed: issue [#518](https://github.com/Preckster/project-sisu/issues/518), topic `sloppy-caller`, the read gives `null`. Issue [#617](https://github.com/preck-dev/project-sisu/issues/617) added the running caller. |
| **Total** | **27** | **0** | 13 are the recursion limit, 5 are the three other topics of pull request #20, 6 are `Intl`, 1 is `caller` and 2 are the steps of site 169 that followed an `Intl` script. |

## Each step

Positions are those of `docs/measurements/compatibility-target-sites.csv`; the number after the slash is the script's number in the recording of its site. After the change the steps of the first four causes run to the end on Boa, as on SpiderMonkey.

| Site / script | Boa before | Boa after | Cause |
| --- | --- | --- | --- |
| 25 / 006 | threw | ok | null or undefined to object |
| 33 / 009, 135, 147 | aborted | ok | recursion limit |
| 34 / `after` | aborted | ok | recursion limit |
| 36 / 014 | threw | ok | `Intl` |
| 49 / 026 | threw | ok | `Intl` |
| 87 / 019, 021, 023, `after` | aborted | ok | recursion limit |
| 95 / 006, 007 | threw | ok | null or undefined to object |
| 95 / 010 | threw | ok | not a callable function |
| 99 / 114 | threw | ok | `caller` (99 / 111 in the recording of 22 December) |
| 101 / 059, 060, 066, `after` | aborted | ok | recursion limit |
| 102 / 018 | threw | ok | `Intl` |
| 120 / 061 | threw | ok | `Intl` |
| 136 / 016 | aborted | ok | recursion limit |
| 150 / 021 | threw | ok | `Intl` |
| 169 / 019 | threw | ok | `Intl` |
| 169 / 034 | threw | ok | a name that the page's loader defines |
| 169 / 035 | threw | ok | not a callable function |
| 175 / 032 | threw | ok | bad length for array |

What the six `Intl` scripts call: `Intl.getCanonicalLocales` and `Intl.ListFormat` (36), `Intl.DateTimeFormat` (49 and 150), `Intl.NumberFormat` (120), `Intl.PluralRules` (169); 102 only names `Intl`.

## The sites whose first aborts were not reproduced

The report's rows (`results/scripts.tsv`) have 32 scripts on 22 sites that aborted on Boa and ran on both SpiderMonkey configurations. The second recording reproduces them on five of those sites (33, 34, 87, 101 and 136, in the tables above). On the other 17 it has no such step. The rows of the recording's first run on Boa as it was pinned (the matrix files of that run, not kept in the repository) say what happened there; the report's rows give only the outcome of the original aborts, not a message, and the pages served different scripts the second time (site 131 had 52 scripts in the report and 1 in the second recording, 047 had 33 and 2, 173 had 9 and 43), so a script of the report cannot be matched to one of the second recording by number. The original scripts are not kept, so what the second recording gave is all that can be told:

| Sites | What the second recording gave on Boa, before the change |
| --- | --- |
| 047, 091, 131, 174, 184 | Every script `ok` on Boa and on both SpiderMonkey configurations. The script that aborted in the report was not served again, or did not abort. |
| 125, 143, 147 | The same scripts `ok` and the same scripts `threw` on Boa and on both SpiderMonkey configurations (3, 9 and 3 that threw); no Boa-only step. |
| 160, 170 | One script that threw on Boa and on SpiderMonkey without compilers and ran on SpiderMonkey with them (160/069, 170/013), so not a gap by the definition used here (`ok` on both). 170 also has two scripts that aborted on all three on the iteration limit. |
| 161, 163, 168, 173, 182 | Scripts that aborted on Boa and on both SpiderMonkey configurations alike (the limit on iteration loops, 161/001, 163/007, 168/034, 173/008 and 182/010 and others; the limit on recursive calls, seven in 163). SpiderMonkey fails these too, so they are not gaps. |
| 163, 167, 171 | One script each that ended on Boa with the limit on recursive calls and threw on both SpiderMonkey configurations (163/127, 167/056, 171/044). Not a gap by the definition (SpiderMonkey does not run it to the end), and with the change it throws a `RangeError` too. |

None of the 17 sites had a script that ended on Boa's limit on recursive calls and ran to the end on SpiderMonkey in the second recording, so the change was not measured on them; nothing is left unexplained that this recording could have told.

## A page that recurses for ever still ends in an error

Before the change a script that recursed for ever ended with a runtime-limit error that script could not catch; now it ends with a `RangeError` that it can. Tests in the fork (`core/engine/src/vm/tests.rs`) show that the process does not overflow its stack and that the context goes on: recursion in script, through `map`, `Reflect.apply`, `bind`, `new`, class constructors with `super`, a getter, a proxy, a generator, `toJSON` and a `replace` callback, in an async function and in an async generator, in a setter, and a promise polyfill that recurses. `preck/js/src/boa/script/runtime.rs` has the same for the runtime of the page (limits of 512 calls and 6 MiB of stack on a thread of 2 MiB), and a script that catches the error and goes on. The same topic fixes a fault that the catching shows: after an error that an outer frame catches, the values of the frames it passed stayed on Boa's stack, so a loop that caught errors grew the stack until it reached the limit.

The recursion limit is not the only thing that can end the process with a stack overflow: deeply nested script (about 350 levels of parentheses or brackets in `eval`) and deeply nested data (`JSON.stringify`, `flat`, `String` of an array nested 10,000 to 30,000 deep) abort it on the 8 MiB of a main thread, where SpiderMonkey throws. None of the 46 scripts does that; the cases and the fix are issue [#517](https://github.com/Preckster/project-sisu/issues/517).

## What changed in Boa, and in the numbers

| | Test262 passed | failed | ignored |
| --- | ---: | ---: | ---: |
| `preck-0.22` at `1c64cbd` (the pin before) | 43,759 | 8,038 | 1,781 |
| with the four topics | 43,760 | 8,037 | 1,781 |

`staging/sm/extensions/recursion.js` passes now; no test lost, none panicked, 81.67% of the 53,578 tests. The unit tests of `boa_engine`, `boa_parser` and `boa_ast` pass (1,143 in `boa_engine`; the topics add their tests).
