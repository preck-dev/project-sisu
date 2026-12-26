<!--
Copyright (c) Preck.Dev

This Source Code Form is subject to the terms of the Mozilla Public
License, v. 2.0. If a copy of the MPL was not distributed with this
file, You can obtain one at https://mozilla.org/MPL/2.0/.
-->

# `surfman` 0.14.0, with changes of ours

The crate as published on crates.io (MIT, Apache-2.0 or MPL-2.0; the licence files are beside this one), without its `Cargo.lock`, its `Cargo.toml.orig` (the repository ignores `*.orig`), its `.github` folder and its `rust-toolchain.toml`. The workspace takes it in place of the published one (`[patch.crates-io]` in the root `Cargo.toml`).

## Told of a reset (issue #1416)

A context made by the published crate is not told of a reset of its device. On ANGLE a context that was lost then shows no sign at all: it can still be made current, and `glGetError` answers that there is no error. Here a context can be asked for with `ContextAttributeFlags::RESET_NOTIFICATION`, after which `glGetGraphicsResetStatus` names the reset.

- `src/context.rs`: the flag.
- `src/base/egl/context.rs`: the two attributes that the flag adds to `eglCreateContext` (`EGL_EXT_create_context_robustness` for OpenGL ES, `EGL_KHR_create_context` for desktop OpenGL, which Mesa gives the engine), and the flag kept in the descriptor.

The WGL and CGL backends ignore the flag.

## Calls of the driver that fail (issue #1884)

- `create_context` (x11, wayland, mesa_surfaceless and ANGLE) destroys the context that it made if it cannot be made current. Before, its drop panicked (Linux) or it stayed (ANGLE).
- `src/test_failures.rs`, with the feature `sm-test-failures`: a test lets the next of these calls, or the making of an ANGLE pbuffer, fail.

## Failures that are errors, not panics (issue #1931)

- `src/angle/device.rs`: a pbuffer or window surface that ANGLE refuses is `SurfaceCreationFailed`, not an assertion.
- `src/angle/device.rs`, `src/base/egl/context.rs`: a failed `eglDestroyContext` or `eglDestroySurface` of a context's own surface is logged, and leaks what it could not destroy.
- `src/chains.rs`: a swap that fails half way keeps both surfaces in the chain, so neither is dropped without being destroyed.

## No surface after a reset (issue #1901)

After a reset of the device the driver creates no GL objects. `src/base/egl/surface.rs` and `src/renderbuffers.rs`: a generic surface that cannot be made is `SurfaceCreationFailed`, not a panic (x11, wayland, mesa_surfaceless), and `src/test_failures.rs` can let it fail.

The changes can be offered to the crate; this folder goes away with a release that has them.
