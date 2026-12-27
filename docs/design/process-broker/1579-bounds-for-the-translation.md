<!-- Copyright (c) Preck.Dev

     This Source Code Form is subject to the terms of the Mozilla Public
     License, v. 2.0. If a copy of the MPL was not distributed with this
     file, You can obtain one at https://mozilla.org/MPL/2.0/. -->

# Check 34: what bounds the translation of a shader (#1579)

**Status:** steps 1, 2 and 3 are built.

ANGLE translates each shader of a page twice: in the script, and in the WebGL thread, which all pages share ([#1216](1216-shaders-translated-by-the-thread.md)). A source has limits for its macros and its length. Some sources below them still take ANGLE too long, or too much memory. The goal:

* No source holds up the WebGL of other pages for more than about a second.
* The memory for one translation has a limit.
* three.js and the conformance shaders are translated as before.

## The decision

**A changed ANGLE that counts its own work and stops at a limit. The WebGL thread no longer waits for a translation. A process of its own for WebGL stays the goal for later, and this does not wait for it.**

| | Mend each slow place in ANGLE | ANGLE counts its work (chosen, with the worst places mended) | A process of its own for WebGL |
| --- | --- | --- | --- |
| Covers | The places that we know | Every place that counts. One that is forgotten is not covered | Every source: the process can be ended from outside |
| The build with one process | Yes | Yes | Not without a second process there |
| The script's own translation | Yes | Yes | No |
| Other pages while one shader is translated | Wait | Go on, since step 3 | Go on, if each page has its own process |
| What it needs | A fork of `mozangle` | The same fork, with more changes | Contexts, their pictures and the graphics driver in another process, with a lockdown for each system |

* **Why not only the known places:** measuring found slow places of several kinds, and nothing says that these are all.
* **Why a time limit is not enough:** the script has one now (step 1). It holds only while the script can be trusted. A content process that has been taken over sends the thread what it likes, so the thread needs a limit of its own. That one cannot be a clock: script and thread must agree on each source, and a clock can give two answers for the same source. A count cannot.
* **Why not the process now:** it is much larger, and it helps neither the build with one process nor the script. It is still the remedy for a fault inside ANGLE, which a count does not stop.

## The steps

1. **Two limits without a change to ANGLE (built).**
   * **The size of a variable.** One variable or uniform block may have 1 MiB, and a larger one is refused, in the script and in the thread. ANGLE has the same limit for variables that are no uniforms. An array of uniform blocks counts as one variable, so its blocks may have 1 MiB together. WebGL 2 promises a page 12 blocks of 16 KiB for a shader.
   * **What a page is told.** `MAX_UNIFORM_BLOCK_SIZE` is the driver's answer, but at most the same 1 MiB. It is the size of one block and says nothing about an array of them.
   * **The time in the script.** If a translation takes the script more than a second, the shader is refused with a line in its log, and the WebGL thread is not told of it. The thread runs the same translation, so it would take about as long there. What counts is the processor time of the script's own thread, so a busy computer does not refuse a shader. The longest shader that was measured on a page of three.js takes 14 ms.
   * **What the time limit is not for.** It does not hold against a content process that has been taken over, because the script alone looks at the clock. It protects the thread in a build where the script is trusted; step 2 has to come before the process split is the default. It also looks at the clock after the translation, so it does not protect the page's own script. And it is a limit for one shader: step 3 is for several pages at once.
2. **A changed ANGLE (built)**, in our fork [`Preckster/mozangle`](https://github.com/Preckster/mozangle) with a pin, like our other forks.
   * **Sizes.** The size of a type is computed from the type, not from a list of its elements. The uniforms are added up before they are packed. The limits for the size of a variable hold for the parameters of a function too.
   * **Known slow places** that search a long list again for each entry do it in one pass.
   * **The number of uniform blocks.** A shader may declare as many as the page is told that it may use (`MAX_VERTEX_UNIFORM_BLOCKS`, `MAX_FRAGMENT_UNIFORM_BLOCKS`). Each element of an array of blocks counts. OpenGL ES counts only the blocks that are used, so a shader that declares more and uses few is refused here.
   * **One counter for each translation:** for memory, for each node that is visited, for written text, and by hand for searches, for comparisons of constants, for long names and for lists outside of ANGLE's own memory. Above 10,000,000 steps the source is refused with a line in its log.
   * **The parser.** It ends only between two of its actions, so no action may grow without a limit. What a struct contains is collected once, the name of a type ends at the limit, and a struct that is nested too deep is not nested further.
   * **Not counted: the preprocessor.** The limits for macros and for the length of a source hold for it ([#1216](1216-shaders-translated-by-the-thread.md)). They are checked before ANGLE sees the source, in the script and in the thread.
   * **Where it ends.** Not every walk through the shader may end in the middle: a later one could rely on what it found. So a translation ends where it can end anyway: the source ends early for the parser, or a pass over the shader fails. Only the walks that write the text, list the variables or give them a first value end in the middle, because nothing that they made is used then.
   * **Why 10,000,000.** The longest shader of three.js, with everything switched on, takes 0.19 million steps, and the longest of 2,323 shaders in the conformance tests 0.04 million. No source that we know takes a second or a gigabyte below the limit (one computer, optimised build).
   * The script keeps its time limit, for what does not count.
3. **The WebGL thread does not wait for ANGLE (built).** A second thread translates, one shader at a time (`components/webgl/waiting.rs`). Meanwhile the messages for that one context are kept in order and wait, and the thread serves the others.
   * **Turns.** A context has one translation at a time, and its next one comes after those of the others. The tabs take turns before their contexts do, because all tabs of a window can share one painter. So many slow shaders of one tab delay the first shader of another by one translation, not by all of them. A frame of another site in a tab shares the turn of that tab, although it has a process of its own.
   * **Limits for what waits.** One context may have 65,536 messages, 1,024 descriptors and 512 MiB of data waiting. All together may have 262,144 messages, 4,096 descriptors and 1 GiB. A message with a sender or with shared memory counts as a descriptor.
   * **Above a limit the shader is given up, not the context.** The driver gets a source that is not valid in its place, so the program does not link, and the messages that waited are handled. For the limit of all together, it is the tab with the most waiting that gives up, and in it the context with the most. So many small contexts of one tab do not make a shader of another tab fail. The thread never waits because a limit is reached. Before this was built, the plan was that the context is lost. But the script does not know lost contexts yet, and it ends when an answer that it waits for is dropped.
   * **What does not wait:** a context that is removed, an image key, and the messages of the first process that name no context.
   * **The end of the browser** waits for the translation that is going on.

## What stays open

* **A loop in ANGLE that does not count** is not limited. A test with random sources compares the count with the time, to find such loops.
* **The graphics driver** compiles what ANGLE wrote, in the WebGL thread. How long it takes is up to the driver. Step 2 also limits the length of that text.

## Tests of step 1

* `check_34_the_limit_for_the_size_of_a_variable` (`components/webgl/shaders.rs`): a uniform block of exactly 1 MiB is translated, one with an element more is refused.
* `check_34_a_page_is_told_no_larger_uniform_block_than_a_shader_may_have` (`components/webgl/webgl_limits.rs`).
* `check_34_a_shader_that_takes_the_script_too_long_is_not_sent` (`components/webgl/shaders.rs`): with a small limit there is a line in the log and no command for the thread. With a large one the same source is sent.
* `check_34_a_long_ordinary_shader_does_not_take_the_script_too_long`: a shader as long as the longest one of three.js, and one of twice the length, with the real limit.
* `check_34_the_time_that_a_thread_waits_does_not_count`.

## Tests of step 2

* In the fork (`src/tests.rs`): the sizes of types and parameters, the number of uniforms, searches and comparisons, members with the same name, types in types, and the counter. A source is allowed the whole of its work and not one step less. Wherever it ends, there is one line in the log and no text.
* `check_34_the_limit_for_the_number_of_uniform_blocks` and `check_34_the_limit_for_the_work` (`components/webgl/shaders.rs`).
* `test_a_shader_that_takes_too_much_work_to_translate_is_refused` (`components/servo/tests/webgl.rs`): a page with the real limit. It reads the line in the log, and draws afterwards.

## Tests of step 3

In `components/webgl/webgl_thread/waiting_tests.rs` (Linux), on the thread's own functions and GL contexts of Mesa's software renderer. The test decides when a translation ends.

* `check_34_a_context_that_waits_for_a_shader_does_not_stop_another`: another context is answered meanwhile, and what waited is done in its order.
* `check_34_a_context_with_too_much_waiting_gives_its_shader_up`, `check_34_with_too_much_waiting_in_all_the_largest_gives_up` and `check_34_with_too_much_waiting_in_all_the_largest_tab_gives_up`: the limits, and that no answer is dropped.
* `check_34_a_context_can_go_while_it_waits`, `check_34_tabs_take_turns_with_their_shaders` (two tabs of one painter), `check_34_a_swap_of_buffers_waits_with_its_context`, `check_34_a_translation_that_panics_keeps_no_context_waiting` and `check_34_what_waits_is_counted`.
