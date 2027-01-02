<!-- Copyright (c) Preck.Dev

     This Source Code Form is subject to the terms of the Mozilla Public
     License, v. 2.0. If a copy of the MPL was not distributed with this
     file, You can obtain one at https://mozilla.org/MPL/2.0/. -->

# Tests of `servo-media-mf`

The `cargo test` steps of this crate in the two build workflows, one row for each command, in alphabetical order of the command. The rules of these tables: [Tests of each crate](../../checks.md#tests-of-each-crate).

| Command | Runs on | What it is |
| --- | --- | --- |
| `cargo test -p servo-media-mf` | Windows | The parameter sets of H.264 and the layout of a picture; and Windows' H.264 and AAC decoders in a child under the lockdown of their process, on two clips of the web platform tests. No decoder outside an AppContainer. |
