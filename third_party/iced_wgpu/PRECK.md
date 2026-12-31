<!--
Copyright (c) Preck.Dev

This Source Code Form is subject to the terms of the Mozilla Public
License, v. 2.0. If a copy of the MPL was not distributed with this
file, You can obtain one at https://mozilla.org/MPL/2.0/.
-->

# `iced_wgpu` 0.14.0, with a change of ours

The crate as published on crates.io (MIT licence, [LICENSE](LICENSE), taken from Iced's tag 0.14.0), without its `Cargo.lock`. The workspace takes it in place of the published one (`[patch.crates-io]` in the root `Cargo.toml`).

## The change (issue #1221)

The published crate notices no lost graphics device (a driver that is updated or fails, a card that is taken away): the window stops being drawn, or the program ends. Here the compositor notes what `wgpu` says of its device, answers `present` with `SurfaceError::Lost`, lets go of everything that holds the device, takes a new adapter and device when Iced asks for the new surface, and makes the renderer again.

- `src/window/compositor.rs`: the change itself, and `loss`, with which `preck-shell --lose-card` takes the device away to try it: `ID3D12Device5::RemoveDevice` on Direct3D 12 (hence the `windows` dependency), `destroy` elsewhere.
- `wgpu` 27 panics where it cannot return a loss as an error (`Surface::present`, mapping a buffer). Such a panic is caught around showing a frame, copying a picture and polling, and goes on if the device is not lost. Its message is still printed.
- `src/window/compositor.rs`, `adapter_info`: the name, backend and type of the latest adapter, for the report of `preck-shell --check-smooth` (issue #1220).
- `src/window/compositor.rs`, `adapter_luid` and `luid_to_be_taken`: which adapter the window draws on, or would, so that the engine can take the same one (issue #1763).
- `src/window/compositor.rs`, `request_from`: an adapter that runs on the processor (WARP, llvmpipe) is refused at the start, so that Iced takes `tiny-skia`, unless `wgpu` is asked for by name (`ICED_BACKEND=wgpu`). On Windows without a card `wgpu` on WARP scrolled more slowly (issue #1221).
- `src/window.rs`: `Surface` is the compositor's own, which knows its device.
- `src/engine.rs`, `src/lib.rs`: the number of the device; what the renderer has on the device can be let go (`Held`); no picture is copied to a lost one (the renderer is replaced only at a later `present`).
- An error that `wgpu` reports for a lost device is let pass; any other still ends the program.

When the card is away for a moment, Windows may offer only its software adapter (WARP): the window takes it, and stays on it until the next loss or start. With no adapter at all it tries again at every frame, and does not go to the software renderer `tiny-skia`.

Iced asks for the new surface with the old one still there, so it is configured at the next `present`: a window can have only one swap chain.

## Pictures that do not wait for the screen (issue #2152)

`src/window/compositor.rs`, `without_waiting`: with `Fifo` and one picture in flight, showing a picture waited two to three pictures of the screen. The program that asks for it gets `Mailbox` where the surface has it, and says by the function that it hands in whether a picture may be shown now, since nothing else holds it back then; one that may not is left out, and the program has the window draw again. `ICED_PRESENT_MODE` still says the mode.

## Merged layers keep their area (issue #2348)

`src/layer.rs`, `Layer::merge`: an empty layer that others are moved into takes their area. Before the renderer draws, `iced_graphics` 0.14.0 merges layers (`layer::Stack::merge`), and where it has passed empty layers on the way, it moves the content into one of those and not into the layer that it compared with. Our empty places over the page have no area (`preck/shell/src/app/places.rs`), so the menu, the list under the address field and the other things that hang there were not drawn. `preck/shell/tests/merged_layers.rs` shows it, without a graphics device.

## What became of each picture (issue #2497)

`src/window/compositor.rs`, `measure_pictures`: for `preck-shell --stats`, the times of waiting for the surface's buffer, drawing and handing over, and on Direct3D 12 the swap chain's own numbers (`GetFrameStatistics`), from which the program tells which pictures the screen showed. Nothing is asked where nobody measures.

## Windows larger than 8192 pixels (issue #2504)

- **The card's own limit.** The published crate asks the card for textures of at most 8192 pixels, or 2048 where the card does not offer the first set of limits, and a larger window ended the program. `src/window/size.rs`, `limits_to_ask`, asks for as much as the card can do. This is Iced's own change, by Luca Stefani: [commit bad80440c6](https://github.com/iced-rs/iced/commit/bad80440c6a5bf6adddc14ecdc6fab209b258f2b), "Set resolution limits as defined by adapter for non-wasm32" (MIT licence, as the crate). A version of Iced that has it needs this part no more.
- **A window that is larger even so** is drawn smaller, in its own shape (ours; `drawn_size` and `fitted`). Direct3D 12 stretches the pictures over the window. Vulkan and GL on Linux do not promise that, and may show the smaller picture in a part of the window. A surface that refuses the smaller pictures is left undrawn until the window has another size, with a line on standard error. The software renderer cannot take over: Iced chooses the renderer only at the start.
- `src/lib.rs`: a screenshot of such a window is drawn smaller and enlarged, and the area of a primitive is never a rounding error longer than the limit, which `wgpu` takes for a fault.

`preck/shell/src/drawing/limits_tests.rs` tries it. The page's picture is made by the engine, with a limit of its own that uses `drawn_size` too (`preck/shell/src/engine/page_size.rs`).

The commit that added the folder holds the crate unchanged; compare with it.
