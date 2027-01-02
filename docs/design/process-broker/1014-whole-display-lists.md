<!-- Copyright (c) Preck.Dev

     This Source Code Form is subject to the terms of the Mozilla Public
     License, v. 2.0. If a copy of the MPL was not distributed with this
     file, You can obtain one at https://mozilla.org/MPL/2.0/. -->

# Check 18: a display list is whole (#1014)

Part of [the broker's design](../process-broker.md). Which pages a list may embed is on [a page of its own](958-embedded-pages.md).

Before a display list from a content process goes on to painting, the gate goes through all of it: the spatial tree, the items with their arrays, and the information that comes with it. The list must be as layout makes it and refer only to what it defines itself. The code is `preck/broker/src/display_list.rs`; it runs on the process's own thread (`Gate:paint`).

A list that breaks a rule is refused and counted, as [section 5.7a](../process-broker.md) says. The next list of the process is looked at as usual, and the other processes notice nothing. Only after a list whose bytes cannot be read at all is no other list of that process read.

## What scene building relies on

| What | The rule at the gate |
| --- | --- |
| The numbers of the spatial tree | The nodes are numbered in turn, after the two that every page has. Each is defined once, and its parent before it |
| References to spatial nodes | Every item, clip, shadow, stacking context and embedded page names a node that the list defines, of its own page |
| Clips and clip chains | Numbered in turn. A chain names clips and a parent that are defined before it, and an item a chain that is defined before it, or none |
| Reference frames | What is in a stacking context or a shadow is in its reference frame, or in one further in. The clips of a chain are in one reference frame, and it is that of what they clip. This does not hold for hit tests, which are not drawn |
| Pushes and pops | What is pushed last is popped first, by its own kind, and nothing is left at the end. A shadow ends before a layer begins or ends. The item of a reference frame is not directly in that of another one: how frames are nested is in the spatial tree |
| Arrays | An array has as many entries as it says. A piece of text has at most `MAX_TEXT_RUN_LENGTH` glyphs, a gradient 2 to 720 colour stops |
| Tiles | A pattern that covers anything has a tile with a size, which is no subnormal number |
| Depth | Spatial nodes, clips and stacking contexts are nested at most 512 deep (`MOST_NESTED`), each counted apart. A stacking context counts with its filters, and one more for a blend mode or a 3D context |
| Size of the scene | The work of building the scene has a bound (`MOST_SCENE_WORK`, #1502): see below |
| Masks | Only a stacking context has the image of a mask among its clips: no other item, no embedded page, and no parent of a clip chain. A stacking context with a mask is no 3D context and not directly in one, and neither is an embedded page |
| Scroll frames and animations | The numbers that painting keeps for a whole window are those of the list's own page. So are the keys of what is bound for an animation: a colour, a transform of a reference frame, the opacity of a stacking context. One other key is taken, `UNSET_BINDING_KEY` (#2756), for the colour of a rectangle that is transparent: nothing ever sets it, and layout needs such a rectangle to stay in the scene |
| What layout never makes | Refused: snapshots, filters of SVG and filters with data, computed transforms, polygons, video in parts, debug markers, raster spaces other than the screen's, and flags for the parts of a browser's window |
| The information's scroll tree | One tree: each node but the first has a parent before it, and is once among that parent's children. The frames of embedded pages are in nodes of it |

**All of it is checked at the gate, and nothing in the WebRender fork.** The gate knows which process sent the list, so it can refuse and count it; scene building knows neither. The gate also works before anything has been changed in painting, and on a thread that no other page waits for. And the fork stays close to its origin, so that a merge of WebRender does not have to carry these rules along. The gate reads with WebRender's own reader. A new kind of item or filter there does not compile in the gate until it has a rule.

**Layout keeps to the 720 colour stops.** In a colour space other than sRGB it adds stops between the colours of a gradient. `MOST_GRADIENT_STOPS` (`components/shared/paint/display_list.rs`) is the number for both sides. Of a longer list, layout keeps that many stops, spread evenly, the first and the last among them.

**Layout keeps to the reference frames.** An element with a transform or a perspective is the containing block of everything in it, so nothing in it is placed by something outside. Its clips begin anew: those from outside belong to a stacking context around it (`visit_stacking_context_reference_frame_info` in `components/layout/display_list/mod.rs`).

**Pages in each other are counted together.** Painting goes down through the embedded pages in one recursion, so for spatial nodes and stacking contexts the 512 are the limit for all the pages of a window that are in each other. The gate sees one list at a time. It says with each list how deep the list goes and how deep in it each embedded page is (`DisplayListDepth`), and the painter adds that up for the lists that WebRender holds (`EmbeddedPages`, `components/paint/embedded_pages.rs`). A new list that is too deep for the place of its page is left out. If a page around it changes, and the page in the frame is too deep then, the page in the frame is taken out: a frame cannot keep the page around it from being painted. This is not counted as a refusal. With every page in one process nobody reads the lists, and the painter adds up nothing.

**Layout puts a flat stacking context between a 3D context and a mask or a frame.** Whether the page in a frame has a mask is not in the list that embeds it, so this holds for every frame.

**Where 512 comes from.** WebRender was given pages in each other, on Linux, in a debug and a release build, with the stack that its threads have in the browser. Every kind of stacking context, filter, blend mode and spatial node was still drawn at 768, counted as above; at 896 the first kinds were not. The limit is two thirds of what was drawn. Windows and macOS were not measured.

**The size of a scene (#1502).** `SceneWork` (`components/shared/paint/scene_work.rs`) counts what building a scene costs beyond one step for each item, before the scene is built. Layout and the gate count with the same code. Layout leaves out what is over the bound and writes that to the log; what it has painted so far stays, and the window goes on. So this holds with every page in one process too. The gate refuses a list that is over the bound all the same, and such a refusal does not [end the process](844-ending-a-process.md) either. These numbers are for one list. What the place of an embedded page adds is counted where the pages come together, in `components/paint/embedded_pages.rs`, with the same bound: a page that is too large for its place is not painted, and the pages around it are. With the process split on, that takes the numbers that the gate counted, never those that a content process sends.

**The size of a whole window (#1502).** WebRender builds a page and all the pages in it as one scene, and builds all of it again when one of them has a new list. So `EmbeddedPages` also adds up the work of all these lists, each with what its place adds, and holds the sum to `MOST_WINDOW_WORK`, 24,000,000. That is the most that the gate lets one list have, so the outermost page never goes over it alone, and it is never left out. The new list of a page in a frame is left out if the list itself is over its frame's share of that sum. Otherwise the frames that are over their shares now give way to it, also if they were there first.

Each page hands out the room that it has: first to its own list, then to its frames, to each with everything inside it. A frame that needs less than an equal part gets what it needs, and the others get equal parts of the rest (#1647). So a frame that keeps to its share is painted whatever the others do, and one that spreads its work over many frames of its own gains nothing by it. If not all have room, the frame with the most work gives way first, and of two with the same work the one that is painted later. If its own list fits into its share, only pages inside it are taken out, by the same rule. All this is written to the log. Until its page sends its next list, a frame that was taken out is empty, and one whose new list was left out shows the list before it, if there was one.

**Where 8,000,000 comes from.** The 200 sites of `docs/measurements/boa-vs-spidermonkey/results/sites.tsv` were loaded live on Linux on 25 December 2026, each for at most 75 seconds, without scrolling or signing in. All 200 painted something, and nothing was left out. The bound holds for three sums, each counted for itself: two of a list, and what its place adds. The highest were 38,650, 11,689 and 1,650, so the bound is more than 200 times what any of them needed. For a whole window the bound is 20 times what any site can have needed: the most was below 1,180,000, taking the largest list of a site for every page that it loaded in that time, 136 pages at most. Some sites show a visitor like this only a small page, so their full pages are not in these numbers. The largest scenes that the gate lets through were drawn in 0.04 to 3.6 seconds, in a debug build on Linux. For the first sum the gate allows twice the bound, because layout notices only a little later that it has gone over; a scene of that size is among those drawn.

**What the gate leaves to painting: how large a transform may be.** Harmless transforms multiply, also across frames, so one list does not show the size that comes out. Painting has to keep it finite itself (#1381).

**A limit that a real page could meet:** a page that nests more than 512 stacking contexts, clips or spatial nodes in each other is not painted with the process split on. Such a list is counted as a refusal too, but not as one of those that [end a process](844-ending-a-process.md): a page's script can nest as deeply as it likes, and other pages may share the process.

## What it costs

The test `figures` in `preck/broker/src/display_list/tests.rs` measures it (`cargo test --release -p preck-broker --lib figures -- --ignored --nocapture`). What it gave is in the description of pull request 1274.

## Tests

The rules are tried in `preck/broker/src/display_list/tests.rs`, with lists made by WebRender's own builder, and with one that holds everything that layout makes. That one, the deepest list and the longest gradients are also drawn by a real WebRender, though not on Windows, where these tests have nothing to draw with. `check_18_a_list_that_is_not_whole_is_refused_and_the_next_is_painted` in `tests/display_list.rs` sends lists through the real gate. That layout keeps to the number of colour stops is tested in `components/layout/display_list/gradient.rs`.

`check_18_a_list_that_is_too_deep_does_not_end_the_process`, next to it, is for the limit on depth, and `check_18_painting_is_told_how_deep_a_list_goes` for what the painter adds up. Its sum is tested in `components/paint/embedded_pages.rs`, and how masks in a 3D context are drawn in `components/servo/tests/preserve_3d.rs`. The mutants are in the description of pull request 1274.
