<!-- Copyright (c) Preck.Dev

     This Source Code Form is subject to the terms of the Mozilla Public
     License, v. 2.0. If a copy of the MPL was not distributed with this
     file, You can obtain one at https://mozilla.org/MPL/2.0/. -->

# Checks 33 to 35 (#400, slice 3: canvas, WebGL, GL players)

Part of [The first process checks what a content process asks for](../process-broker.md). The numbers of sections and of rows F are those of that page.

Each rule and each bound of checks 33 to 35 was taken out of the code, alone, and the test of the check was run (a script that edits the source, runs the test and puts the file back: it fails if the text it edits is not found exactly once). All 33 were caught; 4 first survived (the resize past the total pixels, a canvas given to a process that is gone, `Lock`, `Exit`), and a test was added or changed for each. (The rows about check 35 are history: since #840 a content process has no GL player and no gate for one, and `tests/glplayer.rs` is gone, see [the page on the GL video player](840-gl-video-player.md).)

| Piece taken out | Caught by (`tests/canvas.rs`, `webgl.rs`, `glplayer.rs`) |
| --- | --- |
| 33: a canvas is looked for in what the process holds | `every_command_is_for_a_canvas_that_the_first_process_made_for_the_process` and 2 more |
| 33: the other canvas of `DrawImageInOther` is looked at | `a_batch_is_checked_command_by_command` and 2 more |
| 33: an image key is of a window that the process holds a page of | replaced in round 2 by the per-process rule ([the page on WebGL commands and memory](400-webgl-commands-and-memory.md)) |
| 33: the size of a canvas is bounded | `the_size_and_the_number_of_canvases_are_bounded` |
| 33: the pixels of a resize are bounded | `the_size_and_the_number_of_canvases_are_bounded` (survived at first: a resize past the total is now sent) |
| 33: a canvas that is destroyed is let go of | 3 tests |
| 33: the answer carries the gate and not the thread's sender | 6 tests |
| 33: the canvases of a process that ended are destroyed | `what_the_process_held_is_destroyed_when_the_process_ends` |
| 33: the number of waiting answers is bounded | `the_first_process_waits_for_a_bounded_number_of_answers` |
| 33: a canvas is not given to a process that is gone | `a_canvas_that_is_made_after_the_process_is_gone_is_destroyed` (survived at first) |
| 33: the number and the total pixels of canvases are bounded | `the_size_and_the_number_of_canvases_are_bounded` |
| 34: a context is looked for in what the process holds | 4 tests |
| 34: `Exit`, `ClearPainterResources` are refused | `what_only_the_first_process_sends_is_refused` |
| 34: the window of a context is looked at | `a_context_is_for_a_window_that_the_process_holds_a_page_of` |
| 34: the size, the number and the total pixels of contexts are bounded | `the_size_and_the_number_of_contexts_are_bounded` |
| 34: the answer carries the gate | `the_answer_carries_the_gate_of_the_process_and_not_the_threads_sender` |
| 34: a swap names only contexts that the process holds | 2 tests |
| 34: a layer manager is looked for in what the process holds | replaced by #858: no WebXR command of a content process passes ([the page on the two waits of WebGL](858-two-waits-of-webgl.md)) |
| 34: the contexts of a process that ended are removed | `what_the_process_held_is_removed_when_the_process_ends` |
| 35: a player is looked for in what the process holds | `a_player_is_the_processs_when_the_thread_numbered_it_for_the_process` |
| 35: `Lock` and `Exit` are refused (in `check`, and again in `rule`: both taken out together, as the rule refuses a second time) | `what_only_the_first_process_sends_is_refused` (`Lock` and `Exit` survived at first: the rule refused them a second time, so the pieces are taken out together) |
| 35: the number of players is bounded | `the_number_of_players_is_bounded` |
| 35: the players of a process that ended are unregistered; a player numbered after the process is gone is unregistered | 2 tests |
| 35: what the thread sends to a player is forwarded | `what_the_thread_sends_to_a_player_is_forwarded` |
| the gates read through the IPC router again (`route_preserving_errors`) | `tests/gpu_descriptors.rs`: the first process runs out of descriptors (`router-proxy` panics) |
| `route_bounded` reads through the IPC router again | `tests/gpu_descriptors.rs` (the same) |
| 34: a refusal's way back is leaked (`mem::forget`) | `tests/gpu_descriptors.rs` |

With nothing changed all pass: the broker's tests (36 unit, 3 arms, 1 asks, 8 canvas, 18 embedder, 1 font_descriptors, 5 fonts, 6 glplayer, 1 gpu_descriptors, 21 identifiers, 4 memory_profiler, 1 namespace_descriptors, 19 pages, 21 profilers, 26 rules, 9 webgl); ten runs of canvas, webgl, glplayer and gpu_descriptors together pass; clippy `--deny warnings` passes for `preck-broker` with all targets. The engine's own crates have warnings that were there before (`servo-constellation`'s unused imports and the hang monitor's dead code under `--deny warnings`). The smoke test: default 23/23, `--sandbox` 25/25, `--single-process` 15/15, with `canvas.html` and `webgl.html` among them (the build container draws WebGL in software: the page reads back the red pixel) and no `canvas::`, `webgl::` or `glplayer::` refusal in the log. `glplayer` is in the broker's tests only: GL video is off by default and the container has no GL window.

**The gates are in the engine's path.** With the canvas check and the WebGL context check made to refuse everything, built into `servoshell`, the smoke test fails (21 passed, 2 failed: `canvas.html` and "no content process asked for what it does not hold") and the log has `refused canvas::ProcessBatchMessages`, `refused webgl::WebGLCommand`, `refused webgl::SetImageKey` and `refused webgl::RemoveContext` lines. `webgl.html` itself still passes then: the page does not fail when a command is refused, and the log check is what catches it.
