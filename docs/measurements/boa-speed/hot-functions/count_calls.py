#!/usr/bin/env python3

# Copyright (c) Preck.Dev
#
# This Source Code Form is subject to the terms of the Mozilla Public
# License, v. 2.0. If a copy of the MPL was not distributed with this
# file, You can obtain one at https://mozilla.org/MPL/2.0/.

"""Lets the counter of ../heat/count_by_function.py count who calls whom too. For measuring only, not for a merge.

Usage: count_calls.py BOA_CHECKOUT (one that has the counter already)

Beside each table the browser then writes <process>-<thread>.calls with a line for each pair of functions: the caller,
the called one, the calls, and how many of them came through a built-in function (a callback). A function's number is
its line in the table, from 0. The file holds no text and no name of a script.
"""

import sys
from pathlib import Path

ENGINE = Path(sys.argv[1]) / "core/engine/src"


def edit(path: str, *changes: tuple[int, str, str]) -> None:
    text = (ENGINE / path).read_text(encoding="utf-8")
    for times, old, new in changes:
        assert text.count(old) == times, (path, old, text.count(old))
        text = text.replace(old, new)
    (ENGINE / path).write_text(text, encoding="utf-8")


edit(
    "vm/opcode/simple.rs",
    (
        1,
        "        bytes: usize,\n    }\n",
        "        bytes: usize,\n        number: usize,\n        to: RefCell<Vec<(usize, u64, u64)>>,\n    }\n",
    ),
    (
        1,
        "        static WRITTEN:",
        "        static LAST: Cell<Option<(&'static Heat, usize)>> = const { Cell::new(None) };\n        static WRITTEN:",
    ),
    (
        1,
        "            bytes: code.bytecode.bytes.len(),\n",
        "            bytes: code.bytecode.bytes.len(),\n            number: ALL.with_borrow(Vec::len),\n"
        "            to: RefCell::new(Vec::new()),\n",
    ),
    (
        1,
        "    pub(crate) fn called(code: &CodeBlock) {\n        let heat = of(code);\n",
        """    pub(crate) fn called(code: &CodeBlock, caller: Option<&CodeBlock>, native: bool) {
        let heat = of(code);
        LAST.set(None);
        if let Some(caller) = caller {
            let caller = of(caller);
            let mut to = caller.to.borrow_mut();
            let at = to.iter().position(|t| t.0 == heat.number).unwrap_or_else(|| {
                to.push((heat.number, 0, 0));
                to.len() - 1
            });
            to[at].1 += 1;
            to[at].2 += u64::from(native);
            to.swap(0, at);
            if !native {
                LAST.set(Some((caller, heat.number)));
            }
        }
""",
    ),
    (
        1,
        "    pub(crate) fn to_handler(",
        """    /// The frame pushed last was asked for by a built-in function.
    pub(crate) fn by_native() {
        if let Some((caller, number)) = LAST.take()
            && let Some(to) = caller.to.borrow_mut().iter_mut().find(|t| t.0 == number)
        {
            to.2 += 1;
        }
    }

    pub(crate) fn to_handler(""",
    ),
    (
        1,
        "        WRITTEN.set(Some((Instant::now(), now.elapsed())));\n",
        """        let mut pairs = String::new();
        ALL.with_borrow(|all| {
            for heat in all {
                for (to, calls, native) in heat.to.borrow().iter() {
                    let _ = writeln!(pairs, "{}\\t{to}\\t{calls}\\t{native}", heat.number);
                }
            }
        });
        let _ = std::fs::write(format!("{dir}/{}-{thread}.calls", std::process::id()), pairs);
        WRITTEN.set(Some((Instant::now(), now.elapsed())));
""",
    ),
)
edit(
    "vm/mod.rs",
    (
        1,
        "        opcode::simple::heat::called(&frame.code_block);\n",
        "        opcode::simple::heat::called(\n            &frame.code_block,\n"
        "            callers.last().map(|f| &*f.code_block),\n            frame.exit_early(),\n        );\n",
    ),
)
edit(
    "object/operations.rs",
    (
        2,
        "        context.vm.host_call_depth += 1;\n        let result = context.run().consume();\n",
        "        crate::vm::opcode::simple::heat::by_native();\n"
        "        context.vm.host_call_depth += 1;\n        let result = context.run().consume();\n",
    ),
)
