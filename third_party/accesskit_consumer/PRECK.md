<!--
Copyright (c) Preck.Dev

This Source Code Form is subject to the terms of the Mozilla Public
License, v. 2.0. If a copy of the MPL was not distributed with this
file, You can obtain one at https://mozilla.org/MPL/2.0/.
-->

# `accesskit_consumer` 0.39.3, with changes of ours

The crate as published on crates.io (MIT or Apache-2.0), without its `Cargo.lock` and its `Cargo.toml.orig`. The workspace takes it in place of the published one (`[patch.crates-io]` in the root `Cargo.toml`). It goes away with a release that reads any tree's text without ending the program. Its tests are in `preck/shell/tests/text_of_any_tree.rs`.

## Reading text never ends the program (issue #2458)

- `src/tree.rs`, `src/text.rs` (`repair_text_run`): a text run is kept with a value, and with character lengths, positions, widths and word starts that fit it.
- `src/text.rs`: a line link or a selection that does not point at a fitting text run is taken as none; empty runs are passed over; no step leaves the text.
- `src/iterators.rs`, `src/node.rs`: an id in `labelled_by` or `controls` that is not in the tree is passed over.

## Licence texts

`LICENSE-APACHE`, `LICENSE-MIT` and `LICENSE.chromium` are not in the published package. They are from AccessKit's repository at 6d0a5fef47a2, the commit that the package names.
