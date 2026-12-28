<!-- Copyright (c) Preck.Dev

     This Source Code Form is subject to the terms of the Mozilla Public
     License, v. 2.0. If a copy of the MPL was not distributed with this
     file, You can obtain one at https://mozilla.org/MPL/2.0/. -->

# Tests of `preck-js-measure`

The `cargo test` steps of this crate in the two build workflows, one row for each command, in alphabetical order of the command. The rules of these tables: [Tests of each crate](../../checks.md#tests-of-each-crate).

| Command | Runs on | What it is |
| --- | --- | --- |
| `cargo test -p preck-js-measure --no-default-features --features boa` | Linux | The same tests with the program built on Boa, so that both engines give the same answers to them. |
| `cargo test -p preck-js-measure --no-default-features --features spidermonkey` | Linux | The program of the measurement of Boa against SpiderMonkey ([`measurements/boa-vs-spidermonkey.md`](../../measurements/boa-vs-spidermonkey.md), issue #6), built with SpiderMonkey: the tests run it on small files and check what it reports (`ok`, `threw`, `aborted`, the promise jobs of a file, the stand-in for the page). `./mach test-unit` covers none of them. |
