<!-- Copyright (c) Preck.Dev

     This Source Code Form is subject to the terms of the Mozilla Public
     License, v. 2.0. If a copy of the MPL was not distributed with this
     file, You can obtain one at https://mozilla.org/MPL/2.0/. -->

# Boa: a study: interface objects are made when a script first names them

- **Issue:** [#2650](https://github.com/preck-dev/project-sisu/issues/2650), part of #2119.
- **State, 1 January 2027:** a crude trial, measured. Nothing of it is in the browser.

**In short.** Worth building, for pages with many frames. At position 78 (134 globals) the browser's private memory falls from 1070 to 941 MiB, and an empty frame is made in 1.0 ms in place of 3.8. With ten tabs the gain is small: about 68 MiB of 3494 (2 %), clear only after a collection. A global name that the window does not have itself costs about 95 to 135 ns more for each lookup; at two replayed sites no change in cycles could be seen. A script can notice another order of the window's names, and a few things that the real change has to mend.

## What happens today

With Boa a new window, frame or worker makes the constructor and the prototype object of every interface that it exposes ([`interface-objects.md`](interface-objects.md), decision D7). Since [#2485](late-members.md) the members of a prototype object wait for the first use; the two objects, their constants, static members, names and tables do not. SpiderMonkey's build makes an interface when a script first names it, by a hook on the global object (`resolve_window`).

At position 78 the page and its frames make 134 globals. **With the trial, each of them makes 38 interfaces (median; the most is 61),** not all. Four of the 134 list the names of their window, and the trial makes all interfaces there.

## The hook

**In the engine** (our fork, a module beside `object::late`): the global object gets internal methods of its own. Each that is given a key first looks whether the object has a property of that name. If not, it asks the host, which may define it. Then the ordinary method runs.

- **Nothing is found too early.** What the object's shape names is always a property that has been made, so an inline cache that found one is right, and a hit costs what it does today.
- **Nothing is missed.** An absence must not be read from the shape alone. The engine's short ways that do so (`looks_up_by_shape`, `adds_by_shape`) compare the internal methods and leave such an object out by themselves.
- **A cached property of the global's prototype stays right:** its entry is made after the host has said no to that name, and a name never begins to wait later.

**In the bindings:** the table is there already (`InterfaceObjectMap`, a perfect hash from a name to `define` and `enabled`). The realm keeps which names have been asked for. A name is asked for once: after `delete window.Node` it is gone, as today.

**An object reaches its prototype without the name** (`document.createElement("p")`). That needs nothing new: the generated `Wrap`, `GetProtoObject` and `GetConstructorObject` make what is missing, parents first. The interface is then also put on the global, and its name counts as asked for.

## What a script could notice

Compared by a page with 31 questions, today against the trial.

| Script does | With the trial | In a real change |
| --- | --- | --- |
| `Node`, `window.Node`, `typeof`, `in`, `hasOwn`, the descriptor | The same | |
| `delete`, a write, `defineProperty`, `var` or `function` of this name, before any use | The same: the interface is made first, then the ordinary step runs | |
| Takes the prototype from an object, then names the interface | The same object | |
| Aliases (`webkitURL`), `Image`, `CSS`, `NodeFilter`, another frame's interfaces | The same | |
| `Object.getOwnPropertyNames(window)` | The same 669 names in **another order**; all interfaces are made | No standard gives the order, and SpiderMonkey's build also lists first what was made. The names are listed without making the objects |
| `for`-`in` and `Object.keys` of a window | The same result; all interfaces are made | They ask each name whether it is enumerable. The engine must know that a waiting name is not, or a loop over `window` makes everything |
| Changes `Array.prototype.forEach`, then reads `DOMTokenList.prototype.forEach` | **The changed function** | The functions of `%Array.prototype%` that iterables share are taken when the realm is made, once for the realm |
| `WebAssembly.Module` | Missing at first: `Module` and six more are properties of the namespace, not of the window | The namespace makes them with itself. The trial was mended so before it was measured |
| A preference changes while a page is open | Asked when the interface is made, so a page can get some interfaces by the old and some by the new value | As in SpiderMonkey's build. The page sees no name come or go that it has asked for |
| `Object.preventExtensions` of a worker's global (a window refuses it) | All are made first | The same |

## Cost

One program with a knob, built without a recorded profile, run in turns on one machine that also did other work. Medians of five rounds, the lowest and the highest in brackets. "No read of `length`" is [#2649](https://github.com/preck-dev/project-sisu/issues/2649).

| | Today | No read of `length` | Late interfaces | Both |
| --- | --- | --- | --- | --- |
| Private memory at position 78, a minute after loading, MiB | 1070 (1057 to 1143) | 1033 (1026 to 1072) | **941** (937 to 959) | 947 (940 to 951) |
| The same after "collect now", MiB | 1072 (1058 to 1110) | 1029 (1022 to 1061) | **941** (939 to 955) | 945 (935 to 949) |
| To make an empty frame, ms | 3.8 (3.8 to 4.3) | 3.2 (3.0 to 3.6) | **1.0** (1.0 to 1.1) | 1.0 (1.0 to 1.1) |
| To make a frame and use a few interfaces in it, ms | 4.0 (3.9 to 4.4) | 3.9 (3.8 to 4.8) | **1.9** (1.7 to 2.0) | 2.0 (2.0 to 2.1) |
| Ten tabs, a minute after loading, MiB (three rounds) | 3617 (3570 to 3641) | 3633 (3508 to 3883) | not measured | 3551 (3445 to 3638) |
| The same after "collect now", MiB (three rounds) | 3494 (3477 to 3510) | 3480 (3416 to 3677) | not measured | **3426** (3412 to 3428) |

**With ten tabs the gain is small.** After "collect now" both changes together save 68 MiB, and the ranges do not touch; a minute after loading they overlap. #2649 alone shows no gain beyond the spread there.

At 78 late interfaces save 129 MiB, more than the 99 of the heap profile. One likely part of the difference is what #2649 saves: an interface that is not made has no members to read. **With late interfaces #2649 saves nothing more there.**

**Each lookup of a global name,** in a loop of 300,000 (30,000 for the last row), ns:

| | Today | Late interfaces |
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

| | Today | Late interfaces | Both | Late interfaces against today | Both against today |
| --- | --- | --- | --- | --- | --- |
| Position 57 | 6.50 | 6.40 | 6.30 | -3.6 % ± 4.8 | -2.7 % ± 6.2 |
| Position 89 | 31.71 | 31.08 | 31.02 | +0.2 % ± 3.5 | -0.8 % ± 3.6 |

Nothing is beyond the spread: neither a gain nor a loss by the dearer lookups can be seen there.

## Proposal

**Build it.** The gain on a page with many frames is large (12 % of the memory, 2.8 ms for each frame), and no loss was seen at the two replayed sites. It is no answer to the memory of many tabs. Steps, each a pull request of its own:

1. **#2649 as it is planned.** It is small, and at 78 its median is 37 MiB lower (the ranges overlap). Once step 3 is in, it saves nothing more there.
2. **The hook in our fork:** the module, the two questions to the host (one name, all names) and a list of the waiting names, so that the keys can be listed and asked whether they are enumerable without making an object. Tests: each internal method with a waiting name, a write and a `delete` before the first read, an inline cache that saw an absence before the name was made.
3. **The bindings:** the realm keeps the names asked for; the functions of `%Array.prototype%` are taken with the realm; `WebAssembly` brings its seven. Tests: the questions of the table above as a page, and that a new window has made only what it needs itself.
4. **Workers** in the same way, if 3 shows nothing against it. The trial had them in already.

Before step 3 lands: the web platform tests on Boa as before, both programs built with a recorded profile, and cycles at the replayed sites not beyond the spread.

## What this does not say

- **The web platform tests were not compared** between today and the trial. What a script could notice comes from our own page of questions only.
- Whether a cheaper first check in the hook (the first letter of the name, say) takes away part of the 95 to 135 ns was not measured.
- Ten tabs had three rounds, and only with both changes together.
- The time of a frame is that of an empty one and of one that uses a few interfaces, from a loop. No page's loading time was measured.
- One position was looked at closely (78, with many frames). A page with one window saves the share of one global.
- The lookups are from a build without a recorded profile; a build with one can move them.
- The trial passes every name that is not found through the host. How it behaves when a page makes thousands of names on its window was measured only as the time of each write.
