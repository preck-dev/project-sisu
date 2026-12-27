<!-- Copyright (c) Preck.Dev

     This Source Code Form is subject to the terms of the Mozilla Public
     License, v. 2.0. If a copy of the MPL was not distributed with this
     file, You can obtain one at https://mozilla.org/MPL/2.0/. -->

# Check 34: the WebGL thread translates the shaders itself (#1216)

A page writes its shaders in the languages of WebGL. ANGLE translates them for the driver, and makes them safe on the way: an index stays inside its array, and a variable has a value before it is read. A driver promises neither.

Before, the script did this in the content process and sent the translation. The WebGL thread looked at the lines with a `#` only ([#1158](1158-shader-languages.md)), so it relied on the sender for the rest.

**Now the script sends the page's own source, and the thread translates it.** The driver gets nothing that ANGLE did not write in the first process. Since [#1579](1579-bounds-for-the-translation.md) a second thread beside it translates, so that no page waits for the shader of another. A source that is not valid in the languages of WebGL is refused, whoever sends it.

## How it works

* **One translation, made in two places** (`components/shared/canvas/shader_translation.rs`). The script still translates each shader, because the page may ask at once whether it is valid and what its log says. It keeps those two answers and drops the translation. Both sides run the same code with the same options, so they agree. The script alone also refuses a shader whose translation takes too long ([#1579](1579-bounds-for-the-translation.md)).
* **What the thread knows by itself** (`components/webgl/shaders.rs`): the version of WebGL, the limits and the shader language of the driver, and whether a shader is a vertex or a fragment shader. None of this comes with the command.
* **What the sender says:** the source, and which of the three extensions of WebGL 1 that add words to the language are enabled. A false answer gives the shader words that WebGL has, and no way round ANGLE.
* **A refused source** is not compiled. The script is not told: it sends a source only after it has found it valid.
* **The check of the lines with a `#` is gone.** ANGLE refuses every other version and every unknown extension itself, and the text that it writes needs no check.
* **A source has limits: for its macros and for its length** (`components/shared/canvas/shader_macros.rs`, below). They hold in the script and in the thread, because they are part of the one translation.
* **The stack of the thread** is 8 MiB, not 2 MiB. ANGLE calls itself for the parts of a shader. The script translates a page's shader first. With SpiderMonkey its thread has the same stack, so a shader that is too deep fails there and not in the thread that all pages share. On Boa the script's thread has 64 MiB and does not hold such a shader back; ANGLE refused or took every deep shader tried with 8 MiB (19 kinds, up to 90,000 levels).

## The limit for macros

A shader can define macros, and macros can be made of other macros. ANGLE limits how deep they nest and how many tokens it holds at one time, but not how many they make in all. A short source can ask for more than any computer can do, and ANGLE has no option against it. So both sides look at the macros before ANGLE gets the source, and refuse a source that makes too much: the page reads "this shader is too long, or its macros make too much" in the log of the shader, and a line goes to the log of the browser.

* **The look expands nothing.** It computes a number that is never lower than the work of ANGLE's preprocessor. Each macro is counted once, for itself and for each token of its arguments. All branches of `#if` count, and of several definitions the largest.
* **Where there is no telling, the source is refused.** A call can begin in one macro and end behind it, or get its name from an argument. What such a call repeats cannot be seen in the source. It is taken only if no macro with arguments in the source repeats or expands anything, as in a conformance test that has such a call. No other known shader has one.
* **The numbers.** One token counts as 2, because ANGLE looks at some tokens two times.

| | The limit | The largest known one |
| --- | --- | --- |
| A whole source | 400,000 | 3,314 (three.js) |
| One use of a macro, if there are macros with arguments | 20,000 | 542 (a conformance test), 146 (three.js) |

* **The second limit is ANGLE's own.** It gives up at 10,000 tokens that it holds at one time, and goes on with half an expansion, for which the number would not hold.
* **The known shaders:** the 8,590 sources that the conformance pages below translate, 1,479 shader files of the conformance tests, 461 of other web platform tests, 128 of three.js as it runs and 303 in its modules, and 12 of web sites. None is refused.
* **At the limit for a whole source** the translation took 0.03 to 0.26 seconds, depending on what the macros make.
* **What the look costs:** 0.4 ms on average for a shader of three.js, 1.4 ms at most.
* **It has limits for itself:** how deep macros are made of others (256), how many parameters one has (1,000), and how many tokens it reads.
* **It was compared with ANGLE's preprocessor**, built alone with a counter: four million random sources with macros of every kind, and 960,000 more with characters outside ASCII, of which ANGLE takes each byte for a token. The number was never lower than the count. Names that ANGLE itself defines (`__LINE__`, `GL_ES`) are left out of the count: each gives one token, so they multiply nothing.

## The limit for the length

For some long sources the time that ANGLE takes grows with the square of their length. So a source is refused above one of these:

| | The limit | The largest known valid one | The largest of a real page |
| --- | --- | --- | --- |
| Tokens, with those that macros make, without white space and comments | 100,000 | 25,032 (a conformance test) | 18,202 (three.js) |
| Bytes, with everything | 1,000,000 | 209,121 (the same test) | 86,710 (three.js) |

* **The largest one** is built by `temp-expressions-should-not-crash.html`. The next one, of `long-expressions-should-not-crash.html`, has 20,027 tokens and 180,107 bytes. Both pages are in `conformance/glsl/bugs/`, and both are translated.
* **Seven sources of the 891 conformance pages below are refused**, all of them sources that need not work. No result of a page changes:
  * Six of `conformance/glsl/misc/shader-uniform-packing-restrictions.html`, of 1,026,503 to 1,124,866 bytes. They have 16,385 uniforms of one component, one more than fit, and the page requires that they fail.
  * One of `conformance/glsl/bugs/nested-functions-should-not-crash.html`, with 110,029 tokens: 10,000 functions that call each other. The page ignores whether it works. ANGLE itself refuses the same source with 1,000 functions.
* **How long these sources are depends on the driver:** the first page builds them for as many uniforms as the driver has, here 4,096 vectors.
* **One page that the list of tests leaves out** (`conformance/glsl/bugs/complex-glsl-does-not-crash.html`, disabled for a fault on macOS) builds sources with as many uniforms as fit. By count, 12 of them are over a limit here, with up to 245,780 tokens. The page ignores whether they work. Whether ANGLE would take them was not tried.

The look at the macros counts the tokens on its way. For tokens that macros make, its number is again never lower than what ANGLE makes.

## The choice

| | The thread translates | The thread checks the translated text | The driver's robust mode |
| --- | --- | --- | --- |
| What it covers | Everything that ANGLE does | Only what the check can recognize | Reads from buffers. Not an index into an array of the shader, nor a variable without a value |
| What it needs | The source instead of the translation | A second reader for GLSL, in five versions, that proves that each index is limited and each variable set. ANGLE cannot read its own output for desktop GL | An extension that not every driver has. A context without it would have to be refused |
| Cost for a page | A second translation of each shader, in the thread | A reading of each translation, which is longer than the source | None for each shader. Each access can cost time |

The figures speak for the first one.

## What it costs

Measured with an optimised build on a machine with 32 cores, with other work beside it, and with Mesa's software renderer, whose cache of finished shaders was off:

| | Shaders | Translation, all | Translation, one shader (middle, longest) | The driver, all |
| --- | --- | --- | --- | --- |
| A page of three.js r188 with 64 programs: 16 materials, lights, shadows, fog | 128, of 34 KB on average | 0.44 s | 1.7 ms, 14 ms | 1.4 s to compile and link |
| The shaders of the conformance tests | 1,139, of less than 1 KB | 0.31 s | 0.2 ms, 3.4 ms | 0.46 s to compile |

* **The thread does this work in addition**, before each compile. For the page of three.js that is 3.4 ms for each shader, and less than a third of what the driver takes there.
* **The page does not wait longer for its answers about a shader.** They still come from the script. It waits for the thread when it links a program, as before.
* **The other pages wait too**, because they share the thread, as they already do for the driver's compiler.
* The command carries the page's source instead of the translation. For three.js it is four times as long, because of its comments and of functions that the shader does not use.

## What is left

* **ANGLE now reads a page's source in the first process.** It is a large program in C++, and a fault in it would be a fault there. Before, the compiler of the graphics driver read what a content process sent in the same place, with only the lines with a `#` checked. It is as large, differs on each computer, and was not made for hostile input. Now it reads only what ANGLE wrote.
* **Some sources stay slow to translate**, below all of the limits, and a source can still end the thread, as with the driver's compiler before. The thread is every page's. That is a ticket of its own (#1579), to be done before the process split is the default: [the proposal](1579-bounds-for-the-translation.md) is a changed ANGLE now, and a process of its own for WebGL later, which would also be the remedy for the point above.
* **What a driver makes of ANGLE's text** is up to the driver.

## Tests

* `components/webgl/shaders.rs`: both languages, for every kind of driver; sources of other versions and with other words, which are refused; the protections in the translation; the three extensions; a source of the wrong kind; shaders that are gone.
  * For the limits: chains and calls that make too much, written in many ways; sources just below each limit and just above it; characters outside ASCII; odd sources that are valid.
* `components/webgl/webgl_thread.rs` (Mesa's software renderer, Linux): sources that the driver would take and the thread refuses; the driver gets the translation of the thread.
* `components/servo/tests/webgl.rs`: a page draws with shaders of both languages, and with each of the three extensions.

Taken out once, and a test failed each time:

* **The protections:** the limit for an index; a first value for a local variable, for an output and for `gl_Position`.
* **What the shader is translated for:** version 4.30 instead of 3.30; 3.30 for a driver that has less; the kind of the shader; each of the three extensions.
* **The thread:** the sender's text goes to the driver; shaders that are gone are kept, or all are forgotten.
* **The script:** it sends its translation instead of the source; it does not say which extensions are enabled.

* **The limit for macros:** nobody looks, or an unclear source is taken; each of the two limits; each way in which a call can be unclear; a macro that is not defined where it is used, or that is in its own expansion; long names, continued lines, comments, line ends and numbers that are read in another way than ANGLE reads them; `#elif` and `#line`; the limits of the look itself.
* **The limit for the length:** nobody counts the tokens, or the bytes; only what is written counts, or only what macros make; the ends of lines count; a character outside ASCII counts once.

## Conformance tests

891 pages of WebGL 1 and 2, in an optimised build with Mesa's software renderer, without the change, with it, with it and the limit for macros, and with all limits. All of the 46,889 results are the same, but for those of two pages in each run with the change:

* **`out-of-bounds-uniform-array-access.html` ran out of time with the change.** It needs 9.3 of its 10 seconds without the change, for thousands of draws with one program. Repeated ten times each on a machine with other work, it passed every time with the change and ran out of time every time without it, so the load of the machine decides.
* **`vertex-array-object-and-disabled-attributes.html`** in one run with the change, **`transform_feedback.html`** in the other two (both WebGL 2): the browser had stopped answering before the page began. The WebGL thread was still inside the graphics driver, in a command of the page before. The fault is older than the change: both pages were repeated 25 times behind that same page, and the browser stopped every time, with the change and without it. In the full run without the change that page was the last one of its browser, so no result shows it.
