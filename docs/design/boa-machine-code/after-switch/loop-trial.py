#!/usr/bin/env python3

# Copyright (c) Preck.Dev
#
# This Source Code Form is subject to the terms of the Mozilla Public
# License, v. 2.0. If a copy of the MPL was not distributed with this
# file, You can obtain one at https://mozilla.org/MPL/2.0/.
"""A trial for issue #2215, only to measure: more opcodes run within the loop of Boa's machine.

Usage: loop-trial.py FORK numbers|names

`numbers`: `>>>`, `~` and the comparisons, and bit operations on whole numbers that are stored as doubles.
`names`: that, and reads of a property by name that the inline cache answers.
"""

import sys
from pathlib import Path

root = Path(sys.argv[1]) / "core/engine/src"


def change(name: str, pairs: list) -> None:
    path = root / name
    text = path.read_text()
    for old, new in pairs:
        assert text.count(old) == 1, (name, text.count(old), old)
        text = text.replace(old, new)
    path.write_text(text)


operations = root / "value/operations.rs"
text = operations.read_text()
both = "        let x = self.0.as_integer32()?;\n        let y = other.0.as_integer32()?;\n"
assert text.count(both) == 6, text.count(both)
text = text.replace(both, "        let x = self.as_bits_cheap()?;\n        let y = other.as_bits_cheap()?;\n")
place = "    /// Fast path for the binary `+` operator (numeric only).\n"
assert text.count(place) == 1
text = text.replace(
    place,
    """    /// `ToInt32` of a number, also of one that is stored as a double.
    #[inline]
    #[allow(clippy::cast_possible_truncation)]
    pub(crate) fn as_bits_cheap(&self) -> Option<i32> {
        if let Some(x) = self.0.as_integer32() {
            return Some(x);
        }
        let x = self.0.as_float64()?;
        // The whole part fits an `i64`, whose low half is the answer. `NaN` is not below.
        (x.abs() < 9.0e18).then(|| x as i64 as i32)
    }

"""
    + place,
)
operations.write_text(text)

arms = """                Opcode::UnsignedShiftRight => binary!(opcode, ushr_fast),
                Opcode::LessThan => compare!(opcode, lt_fast),
                Opcode::LessThanOrEq => compare!(opcode, le_fast),
                Opcode::GreaterThan => compare!(opcode, gt_fast),
                Opcode::GreaterThanOrEq => compare!(opcode, ge_fast),
                Opcode::BitNot => {
                    let ([value], next) = read::<[u32; 1]>(code, pc + 1);
                    let Some(bits) = register!(value).as_bits_cheap() else {
                        return Some((opcode, pc));
                    };
                    set!(value, JsValue::new(!bits));
                    pc = next;
                }
"""
if sys.argv[2] == "names":
    arms += """                Opcode::GetPropertyByName => {
                    let ([dst, object, index], next) = read::<[u32; 3]>(code, pc + 1);
                    let object: *const JsValue = register!(object);
                    // SAFETY: As in `binary`.
                    let found = super::get::property::get_cached(unsafe { &*object }, index.into(), self);
                    let Some(value) = found else {
                        return Some((opcode, pc));
                    };
                    set!(dst, value);
                    pc = next;
                }
"""
    change(
        "vm/opcode/get/property.rs",
        [("#[inline(always)]\nfn get_cached(", "#[inline(always)]\npub(crate) fn get_cached(")],
    )
    get = root / "vm/opcode/get/mod.rs"
    get.write_text(get.read_text().replace("\nmod property;", "\npub(crate) mod property;"))
    opcodes = root / "vm/opcode/mod.rs"
    opcodes.write_text(opcodes.read_text().replace("\nmod get;", "\npub(crate) mod get;"))

shift = "                Opcode::ShiftRight => binary!(opcode, shr_fast),\n"
strict = "        macro_rules! strict {\n"
change(
    "vm/opcode/simple.rs",
    [
        (shift, shift + arms),
        (
            strict,
            """        macro_rules! compare {
            ($opcode:expr, $fast:ident) => {{
                let ([dst, lhs, rhs], next) = read::<[u32; 3]>(code, pc + 1);
                let lhs: *const JsValue = register!(lhs);
                let rhs: *const JsValue = register!(rhs);
                // SAFETY: As in `binary`.
                let Some(holds) = (unsafe { (*lhs).$fast(&*rhs) }) else {
                    return Some(($opcode, pc));
                };
                set!(dst, JsValue::new(holds));
                pc = next;
            }};
        }
"""
            + strict,
        ),
    ],
)
