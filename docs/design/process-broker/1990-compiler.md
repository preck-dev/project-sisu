<!-- Copyright (c) Preck.Dev

     This Source Code Form is subject to the terms of the Mozilla Public
     License, v. 2.0. If a copy of the MPL was not distributed with this
     file, You can obtain one at https://mozilla.org/MPL/2.0/. -->

# Check 68: the WebAssembly compilers of a content process (#1990)

Part of [The first process checks what a content process asks for](../process-broker.md).

A content process may not start a program, so it asks the first process for a compiler of each WebAssembly module: one process that compiles one module and ends. The first process starts it, gives the asker its ends of two channels and keeps neither, and holds its wall time. The module and the compiled code never pass through the first process.

**What the first process lets through.**

- At most two compiles of one process that run or wait. A third is answered with no compiler.
- The first process names the asker itself. A `Stop` ends a compile only if its sender has one with that number.
- That the asker is gone is said by the first process only, when the last sender of the channel is gone; it ends what the asker still had.

Two compilers run at once in the whole browser. An asker is given a second only while no other asker waits for its first.

**What it does not do.** With the process split off, the pages run in the first process, and a compiler gives limits on time and memory but no isolation.
