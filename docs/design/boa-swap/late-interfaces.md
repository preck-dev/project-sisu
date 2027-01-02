<!-- Copyright (c) Preck.Dev

     This Source Code Form is subject to the terms of the Mozilla Public
     License, v. 2.0. If a copy of the MPL was not distributed with this
     file, You can obtain one at https://mozilla.org/MPL/2.0/. -->

# Boa: a study: interface objects are made when a script first names them

- **Issue:** [#2650](https://github.com/preck-dev/project-sisu/issues/2650), part of #2119.
- **State:** built with [#2679](https://github.com/preck-dev/project-sisu/issues/2679), for windows and workers; see [As built](#as-built). The rest of the page is the study before it, a crude trial and its figures.

**In short.** Worth building, for pages with many frames. Counted from `dev` as it is now, with [#2657](https://github.com/preck-dev/project-sisu/pull/2657) (the first part of #2649) in it: at position 78 (134 globals) the browser's private memory falls from 1033 to 941 MiB, and an empty frame is made in 1.0 ms in place of 3.2. With ten tabs no gain is shown. A global name that the window does not have itself costs about 95 to 135 ns more for each lookup; at two replayed sites no change in cycles could be seen. A script can notice another order of the window's names, and a few things that the real change has to mend.

## As built

**In the fork** (topic `late-names`, `boa_engine::object::late_names`): `defer::<T>(object)` with a `LateNames` of the host, which has three questions: is this name waiting, make it, which names are waiting. A look-up asks once; the trial asked up to four times. The object gets a shape of its own.

**In the stand-in** (`preck/js/src/boa/dom/late_interfaces.rs`): `defer_interfaces(cx, global, table)`. The world keeps the names that were asked for. **The cheap first check** is the first letter of the name, against the first letters in the table. Capital letters alone would not do: `console` is in the table too.

**In the glue:** `Wrap` of every global calls `defer_all_exposed_interfaces`, so workers and worklets have it as well. SpiderMonkey's build is not changed.

What is different from the trial, or was found while building:

- **A page's own `Module` is left alone.** The trial made the interfaces of `WebAssembly` as properties of the global first and then moved them. Made that late, this would have overwritten a `var Module` of the page, which many WebAssembly programs have. They are made on the namespace only, together with it, and are no names of the global's table.
- **The names are listed without making an interface,** and `Object.keys`, `for`-`in` and the like leave a waiting name out without asking for it, also through the `WindowProxy`.
- **The global of a worker makes all its interfaces when its names are listed.** Some names of the table are aliases that only a window has (`webkitURL`), and the table does not say which.
- **The functions of `%Array.prototype%`** that interfaces share are taken when the realm becomes a world.
- **The error types of `WebAssembly`** no longer depend on the page's built-ins. They were made by a script of our own, which ran with the realm; they are native functions now, made of the realm's intrinsics.

**Tests:** `object/late_names/tests.rs` in the fork; the questions of the table below as a page, with a frame and a worker (`tests/boa/window-proxy/late-interfaces.html`); `a_new_window_has_made_only_the_interfaces_that_it_needs` in `tests/unit/script/glue.rs`: the window of an empty page makes 12 interfaces.

**Figures.** Two programs with a recorded profile, before and after, in turns, five rounds, on a busy build machine (load 26 as they ended); the median, and the least and the most in brackets. **The two programs differ by more than this change:** "before" has the fork at `d0f8ea41`, "after" at `501b67b14`, the topic before its merge, which also holds the fork's pull requests 242 and 243 (`Error.isError`, `Array.fromAsync`). So a small difference in the two tables below need not come from late interfaces. The pin is `00ff4609` now; it holds seven more pull requests of the fork (245 to 247 and 249 to 252), which neither program has.

| | Before | After |
| --- | --- | --- |
| An empty frame, 30 of them, ms each | 3.7 (3.1 to 3.9) | 1.0 (1.0 to 1.3) |
| A frame whose script uses an element, an event and a list, 30 of them, ms each | 4.4 (4.1 to 5.3) | 2.0 (1.9 to 2.2) |
| An empty frame, 100 of them, ms each | 3.9 (3.5 to 4.0) | 1.3 (1.2 to 1.4) |
| `document`, ns | 174 (162 to 190) | 180 (162 to 222) |
| `Node`, already made, ns | 55 (46 to 67) | 55 (52 to 74) |
| `typeof notThere`, ns | 631 (618 to 694) | 672 (591 to 678) |
| `window.notThere`, ns | 740 (687 to 1060) | 741 (696 to 917) |
| `"notThere" in window`, ns | 807 (674 to 959) | 805 (698 to 918) |
| `window.addEventListener`, ns | 546 (476 to 677) | 569 (567 to 634) |
| `addEventListener`, ns | 300 (262 to 353) | 348 (274 to 474) |
| A new property of `window`, ns | 596 (565 to 748) | 696 (632 to 1075) |
| `window.Node`, already made, ns (four rounds) | 140 (120 to 160) | 206 (185 to 212) |
| `window.URL`, already made, ns (four rounds) | 152 (131 to 156) | 201 (170 to 229) |
| `window.Mine = i`, a property that is there, ns (four rounds) | 335 (318 to 363) | 465 (433 to 477) |

The frames are faster beyond the spread. Of the look-ups, the 95 to 135 ns that the trial cost for a name that is not there are not seen any more; in every row of a name that begins with a small letter the two ranges overlap, so a smaller cost, most likely for a new property and for an inherited name, is neither shown nor ruled out.

**One look-up does cost more:** a property that the window has, whose name begins with a letter of the table, read or written through `window.` (the last three rows, measured apart from the others, in turns): about 50 to 130 ns. The bare name (`Node`) costs the same as before, and so does a name with such a letter that is not there (two rounds). The likely cause, from the code: the hook asks the host before it looks at the object's own property. To look there first is a change for the fork.

The memory at position 78 was not measured again: the 941 MiB are the trial's.

**Instructions of the script threads** of the same two programs over the replayed sites, in turns (median, and the least and the most, in thousand millions):

| Position | Rounds | Before | After |
| --- | --- | --- | --- |
| 57 | 17 | 9.43 (8.51 to 9.54) | 9.32 (8.40 to 9.43) |
| 89 | 17 | 57.0 (36.2 to 63.9) | 58.0 (29.7 to 65.0) |
| 100 | 3 | 69.9 (69.8 to 69.9) | 69.7 (69.7 to 70.6) |

57 does one of two amounts of work, in both programs equally often, and each is about 1 % less now. At 100 nothing changes beyond the spread. 89 does another amount of work in each visit, so a difference of a few per cent cannot be seen there. Cycles were not counted. The web platform tests before and after are in the pull request.

## What happened before

With Boa a new window, frame or worker made the constructor and the prototype object of every interface that it exposes ([`interface-objects.md`](interface-objects.md), decision D7). Since [#2485](late-members.md) the members of a prototype object wait for the first use; the two objects, their constants, static members, names and tables do not. SpiderMonkey's build makes an interface when a script first names it, by a hook on the global object (`resolve_window`).

At position 78 the page and its frames make 134 globals. **With the trial, each of them makes 38 interfaces (median; the most is 61),** not all. That is without four of the 134, which list the names of their window, so that the trial makes all interfaces there; with them the median is 39.5 and the most 416.

## The hook

[`interface-objects.md`](interface-objects.md) (D7, "What a lazier way would need") already names the three parts: a hook on the global object, the table of names without the objects, and the parent first. This is how the trial does them.

**In the engine** (our fork, a module beside `object::late`): the global object gets internal methods of its own. Each that is given a key first looks whether the object has a property of that name. If not, it asks the host, which may define it. Then the ordinary method runs.

- **Nothing is found too early.** What the object's shape names is always a property that has been made, so an inline cache that found one is right, and a hit costs what it does today.
- **Nothing is missed.** An absence must not be read from the shape alone. The engine's short ways that do so (`looks_up_by_shape`, `adds_by_shape`) compare the internal methods and leave such an object out by themselves.
- **A cached property of the global's prototype stays right:** its entry is made after the host has said no to that name, and a name never begins to wait later.

**In the bindings:** the table is there already (`InterfaceObjectMap`, a perfect hash from a name to `define` and `enabled`). The realm keeps which names have been asked for. A name is asked for once: after `delete window.Node` it is gone, as today.

**An object reaches its prototype without the name** (`document.createElement("p")`). That needs nothing new: the generated `Wrap`, `GetProtoObject` and `GetConstructorObject` make what is missing, parents first. The interface is then also put on the global, and its name counts as asked for.

## What a script could notice

Most rows were compared by a page with 31 questions, with and without the trial. Four were not asked there and are marked: three come from reading the code, one was found while building the trial.

| Script does | With the trial | In a real change |
| --- | --- | --- |
| `Node`, `window.Node`, `typeof`, `in`, `hasOwn`, the descriptor | The same | |
| `delete`, a write, `defineProperty`, `var` or `function` of this name, before any use | The same: the interface is made first, then the ordinary step runs | |
| Takes the prototype from an object, then names the interface | The same object | |
| Aliases (`webkitURL`), `Image`, `CSS`, `NodeFilter`, another frame's interfaces | The same | |
| `Object.getOwnPropertyNames(window)` | The same 669 names in **another order**; all interfaces are made | No standard gives the order, and SpiderMonkey's build also lists first what was made. The names are listed without making the objects |
| `Object.keys` of a window; `for`-`in` (*not asked, from the code*) | The same result; all interfaces are made | They ask each name whether it is enumerable. The engine must know that a waiting name is not, or a loop over `window` makes everything |
| Changes `Array.prototype.forEach`, then reads `DOMTokenList.prototype.forEach` | **The changed function** | The functions of `%Array.prototype%` that iterables share are taken when the realm is made, once for the realm |
| `WebAssembly.Module` (*not asked, found while building*) | Missing at first: `Module` and six more are properties of the namespace, not of the window | The namespace makes them with itself. The trial was mended so before it was measured |
| A preference changes while a page is open (*not asked, from the code*) | Asked when the interface is made, so a page can get some interfaces by the old and some by the new value | As in SpiderMonkey's build. The page sees no name come or go that it has asked for |
| `Object.preventExtensions` of a worker's global (a window refuses it; *not asked, from the code*) | All are made first | The same |

## Cost

One program with a knob, built without a recorded profile, run in turns on one machine that also did other work. Medians of five rounds, the lowest and the highest in brackets. "No read of `length`" is the change of [#2649](https://github.com/preck-dev/project-sisu/issues/2649). Its code is on `dev` since #2657, so **that column stands for `dev` today,** and what late interfaces add is counted from it. The trial was built before #2657 landed.

| | Before #2649 | No read of `length` (`dev` today) | Late interfaces | Both |
| --- | --- | --- | --- | --- |
| Private memory at position 78, a minute after loading, MiB | 1070 (1057 to 1143) | 1033 (1026 to 1072) | **941** (937 to 959) | 947 (940 to 951) |
| The same after "collect now", MiB | 1072 (1058 to 1110) | 1029 (1022 to 1061) | **941** (939 to 955) | 945 (935 to 949) |
| To make an empty frame, ms | 3.8 (3.8 to 4.3) | 3.2 (3.0 to 3.6) | **1.0** (1.0 to 1.1) | 1.0 (1.0 to 1.1) |
| To make a frame and use a few interfaces in it, ms | 4.0 (3.9 to 4.4) | 3.9 (3.8 to 4.8) | **1.9** (1.7 to 2.0) | 2.0 (2.0 to 2.1) |
| Ten tabs, a minute after loading, MiB (three rounds) | 3617 (3570 to 3641) | 3633 (3508 to 3883) | not measured | 3551 (3445 to 3638) |
| The same after "collect now", MiB (three rounds) | 3494 (3477 to 3510) | 3480 (3416 to 3677) | not measured | **3426** (3412 to 3428) |

**At 78 late interfaces save 92 MiB more than #2649 does** (9 %; the median of the rounds, which show 67, 92, 98, 71 and 135). From before #2649 it is 129 MiB, but the two gains do not add up: with late interfaces #2649 saves nothing more there, because an interface that is not made has no members to read.

**An empty frame takes 2.2 ms less** (3.2 to 1.0), and one that uses a few interfaces 2.0 ms less (3.9 to 1.9).

**With ten tabs no gain from late interfaces is shown.** After "collect now" both changes together, against #2649 alone, show 249 and 68 MiB less and then 10 more in the three rounds, and the ranges overlap. Against the browser before #2649 both together save 68 MiB (2 %) there; a minute after loading those ranges overlap too. #2649 alone shows no gain beyond the spread in these three rounds; #2657 measured 233 MiB less for it a minute after loading (the median of five rounds, one of them the other way).

**Each lookup of a global name,** in a loop of 300,000 (30,000 for the last row), ns:

| | Before #2649 | Late interfaces |
| --- | --- | --- |
| The window has it: `document` | 148 | 149 |
| The window has it: `Node` | 39 | 39 |
| Nobody has it: `typeof notThere` | 458 | 561 |
| Nobody has it: `window.notThere` | 657 | 775 |
| Nobody has it: `"notThere" in window` | 601 | 695 |
| Its prototype chain has it: `window.addEventListener` | 422 | 555 |
| Its prototype chain has it: `addEventListener` | 292 | 408 |
| A write: `window["made" + i % 1000] = i` | 662 | 772 |

So a name that the window has itself costs nothing more, and any other about 95 to 135 ns.

**CPU cycles of the script threads at two replayed sites,** until ten seconds after loading, 10 rounds in turns, on another machine than the rest; a round with a load above 6 was done again. Medians in thousand millions; the differences with their 95 % range:

| | Before #2649 | Late interfaces | Both | Late interfaces against before | Both against before |
| --- | --- | --- | --- | --- | --- |
| Position 57 | 6.50 | 6.40 | 6.30 | -3.6 % ± 4.8 | -2.7 % ± 6.2 |
| Position 89 | 31.71 | 31.08 | 31.02 | +0.2 % ± 3.5 | -0.8 % ± 3.6 |

Nothing is beyond the spread: neither a gain nor a loss by the dearer lookups can be seen there.

## Proposal

**Build it,** for pages with many frames. On top of what is on `dev`, such a page gains 9 % of the memory and 2.2 ms for each empty frame, and no loss was seen at the two replayed sites. It is no answer to the memory of many tabs. Steps, each a pull request of its own:

1. **#2649: its code is in** (#2657). Once step 3 is in, it saves nothing more at 78.
2. **The hook in our fork:** the module, the two questions to the host (one name, all names) and a list of the waiting names, so that the keys can be listed and asked whether they are enumerable without making an object. Tests: each internal method with a waiting name, a write and a `delete` before the first read, an inline cache that saw an absence before the name was made.
3. **The bindings:** the realm keeps the names asked for; the functions of `%Array.prototype%` are taken with the realm; `WebAssembly` brings its seven. Tests: the questions of the table above as a page, and that a new window has made only what it needs itself.
4. **Workers** in the same way, if 3 shows nothing against it. The trial had them in already.

Before step 3 lands: the web platform tests on Boa as before, both programs built with a recorded profile, and cycles at the replayed sites not beyond the spread.

## What this does not say

- **The web platform tests were not compared** between today and the trial. What a script could notice comes from our own page of questions only.
- Whether a cheaper first check in the hook (the first letter of the name, say) takes away part of the 95 to 135 ns was not measured.
- Ten tabs had three rounds, and late interfaces were measured there only together with #2649.
- The cycles were not measured with #2649 alone, so there is no figure for them against `dev` today.
- The time of a frame is that of an empty one and of one that uses a few interfaces, from a loop. No page's loading time was measured.
- One position was looked at closely (78, with many frames). A page with one window saves the share of one global.
- The lookups are from a build without a recorded profile; a build with one can move them.
- The trial passes every name that is not found through the host. How it behaves when a page makes thousands of names on its window was measured only as the time of each write.
