#!/usr/bin/env python3

# Copyright (c) Preck.Dev
#
# This Source Code Form is subject to the terms of the Mozilla Public
# License, v. 2.0. If a copy of the MPL was not distributed with this
# file, You can obtain one at https://mozilla.org/MPL/2.0/.

"""Puts a counter into a checkout of the fork (made for 52c01cd1): opcodes for each function. Not for a merge.

Usage: count_by_function.py BOA_CHECKOUT

The browser built with it writes OPCOUNT_DIR/<process>-<thread>.tsv, again and again while scripts run (one
process only: content processes get no environment). For each function it has the calls, the jumps back within
the loop of the machine, the bytes of its bytecode, and how often each opcode ran while the function was cold
or hot. The heat is the number of its calls and jumps back so far: up to 100, 1,000, 10,000, and more.
The file holds no text and no name of a script.
"""

import sys
from pathlib import Path

ENGINE = Path(sys.argv[1]) / "core/engine/src"

COUNTER = """
/// MEASUREMENT ONLY: which opcodes run in which function, and how hot the function was then.
pub(crate) mod heat {
    use crate::vm::CodeBlock;
    use std::{
        cell::{Cell, RefCell},
        fmt::Write,
        time::{Duration, Instant},
    };

    #[derive(Debug)]
    pub(crate) struct Heat {
        calls: Cell<u64>,
        backs: Cell<u64>,
        step: Cell<usize>,
        ran: [[Cell<u32>; 256]; 4],
        bytes: usize,
    }

    thread_local! {
        static ALL: RefCell<Vec<&'static Heat>> = const { RefCell::new(Vec::new()) };
        static WRITTEN: Cell<Option<(Instant, Duration)>> = const { Cell::new(None) };
        static TO_HANDLER: [Cell<u64>; 256] = const { [const { Cell::new(0) }; 256] };
    }

    impl Heat {
        #[inline(always)]
        pub(crate) fn ran(&self, opcode: u8) {
            let count = &self.ran[self.step.get() & 3][opcode as usize];
            count.set(count.get().saturating_add(1));
        }

        fn warmer(&self) {
            let step = match self.calls.get() + self.backs.get() {
                0..=100 => 0,
                101..=1_000 => 1,
                1_001..=10_000 => 2,
                _ => 3,
            };
            self.step.set(step);
        }

        pub(crate) fn back(&self) {
            self.backs.set(self.backs.get() + 1);
            self.warmer();
        }
    }

    pub(crate) fn of(code: &CodeBlock) -> &'static Heat {
        if let Some(heat) = code.heat.get() {
            return heat;
        }
        let heat: &'static Heat = Box::leak(Box::new(Heat {
            calls: Cell::new(0),
            backs: Cell::new(0),
            step: Cell::new(0),
            ran: [const { [const { Cell::new(0) }; 256] }; 4],
            bytes: code.bytecode.bytes.len(),
        }));
        code.heat.set(Some(heat));
        ALL.with_borrow_mut(|all| all.push(heat));
        heat
    }

    /// A frame of this code was pushed.
    pub(crate) fn called(code: &CodeBlock) {
        let heat = of(code);
        heat.calls.set(heat.calls.get() + 1);
        heat.warmer();
    }

    pub(crate) fn to_handler(opcode: u8) {
        TO_HANDLER.with(|t| t[opcode as usize].set(t[opcode as usize].get() + 1));
    }

    /// The outermost run ends: writes the file if the last time was long ago, measured by what writing costs.
    pub(crate) fn rest() {
        let now = Instant::now();
        if let Some((at, took)) = WRITTEN.get()
            && now - at < (took * 20).max(Duration::from_millis(300))
        {
            return;
        }
        let Ok(dir) = std::env::var("OPCOUNT_DIR") else {
            return;
        };
        let mut text = String::from("opcodes");
        TO_HANDLER.with(|t| {
            for (i, n) in t.iter().enumerate() {
                let _ = write!(text, "\\t{i}:{:?}:{}", super::Opcode::decode(i as u8), n.get());
            }
        });
        text.push('\\n');
        ALL.with_borrow(|all| {
            for heat in all {
                let _ = write!(text, "{}\\t{}\\t{}", heat.calls.get(), heat.backs.get(), heat.bytes);
                for step in &heat.ran {
                    text.push('\\t');
                    for (i, n) in step.iter().enumerate().filter(|(_, n)| n.get() > 0) {
                        let _ = write!(text, "{i}:{},", n.get());
                    }
                }
                text.push('\\n');
            }
        });
        let thread = format!("{:?}", std::thread::current().id()).replace(['(', ')'], "");
        let _ = std::fs::write(format!("{dir}/{}-{thread}.tsv", std::process::id()), text);
        WRITTEN.set(Some((Instant::now(), now.elapsed())));
    }
}
"""


def edit(path: str, *pairs: tuple[str, str]) -> None:
    text = (ENGINE / path).read_text(encoding="utf-8")
    for old, new in pairs:
        assert text.count(old) == 1, (path, old, text.count(old))
        text = text.replace(old, new)
    (ENGINE / path).write_text(text, encoding="utf-8")


edit(
    "vm/opcode/simple.rs",
    (
        "        let code: *const [u8] = &raw const *frame.code_block.bytecode.bytes;\n",
        "        let heat = heat::of(&frame.code_block);\n        let mut last = pc;\n"
        "        let code: *const [u8] = &raw const *frame.code_block.bytecode.bytes;\n",
    ),
    (
        "            let opcode = Opcode::decode(*code.get(pc)?);\n",
        "            let opcode = Opcode::decode(*code.get(pc)?);\n"
        "            if pc < last {\n                heat.back();\n            }\n"
        "            last = pc;\n            heat.ran(opcode as u8);\n",
    ),
)
with open(ENGINE / "vm/opcode/simple.rs", "a", encoding="utf-8") as handle:
    handle.write(COUNTER)
edit("vm/opcode/mod.rs", ("\nmod simple;\n", "\npub(crate) mod simple;\n"))
edit(
    "vm/code_block.rs",
    (
        "    pub(crate) debug_id: u64,\n",
        "    pub(crate) debug_id: u64,\n\n    #[unsafe_ignore_trace]\n"
        "    pub(crate) heat: Cell<Option<&'static crate::vm::opcode::simple::heat::Heat>>,\n",
    ),
    (
        "            debug_id: CodeBlock::get_next_codeblock_id(),\n",
        "            debug_id: CodeBlock::get_next_codeblock_id(),\n            heat: Cell::new(None),\n",
    ),
)
edit(
    "bytecompiler/mod.rs",
    (
        "            debug_id: CodeBlock::get_next_codeblock_id(),\n",
        "            debug_id: CodeBlock::get_next_codeblock_id(),\n            heat: Cell::new(None),\n",
    ),
)
edit(
    "vm/mod.rs",
    (
        "        self.frames.push(frame);\n",
        "        opcode::simple::heat::called(&frame.code_block);\n        self.frames.push(frame);\n",
    ),
    (
        "        while let Some((opcode, pc)) = self.next_opcode() {\n",
        "        while let Some((opcode, pc)) = self.next_opcode() {\n"
        "            opcode::simple::heat::to_handler(opcode as u8);\n",
    ),
    (
        "                ControlFlow::Break(()) => return self.take_completion(),\n            }\n        }\n\n"
        "        CompletionRecord::Throw(JsError::from_native(JsNativeError::error()))\n    }\n\n    /// Checks if",
        "                ControlFlow::Break(()) => {\n                    if self.vm.frames.len() <= 2 {\n"
        "                        opcode::simple::heat::rest();\n                    }\n"
        "                    return self.take_completion();\n                }\n            }\n        }\n\n"
        "        CompletionRecord::Throw(JsError::from_native(JsNativeError::error()))\n    }\n\n    /// Checks if",
    ),
)
