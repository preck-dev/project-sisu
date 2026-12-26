# Copyright (c) Preck.Dev
#
# This Source Code Form is subject to the terms of the Mozilla Public
# License, v. 2.0. If a copy of the MPL was not distributed with this
# file, You can obtain one at https://mozilla.org/MPL/2.0/.

"""Mutants of the topic typed-elements that the first list missed (issue #561)."""

FEATURES = "boa_engine/annex-b,boa_engine/float16,boa_engine/intl_bundled,boa_engine/xsum"
TESTS = [["-p", "boa_engine", "--features", FEATURES, "--lib", "--", "typed_array", "conversions", "neg_of_the_smallest"]]
ENGINE = "core/engine/src/"
OBJECT = ENGINE + "builtins/typed_array/object.rs"
KINDS = ENGINE + "builtins/typed_array/mod.rs"
SIMPLE = ENGINE + "vm/opcode/simple.rs"
OPS = ENGINE + "value/operations.rs"
BUILTIN = ENGINE + "builtins/typed_array/builtin.rs"

MUTANTS = [
    ("elements: a read without the bounds of the view", OBJECT,
     "    let Some(index) = array.validate_index_u64(index.into(), bytes.len()) else {\n        return Some(JsValue::undefined());\n    };\n",
     "    let index = u64::from(index);\n"),
    ("elements: a write without the bounds of the view", OBJECT,
     "    let place = array\n        .validate_index_u64(index.into(), bytes.len())\n", "    let place = Some(u64::from(index))\n"),
    ("elements: a detached buffer takes every value", OBJECT, "        return array.kind.write_number(value, None);\n", "        return true;\n"),
    ("elements: Int8 is read as Uint8", KINDS, "i8::from_ne_bytes(*bytes.first_chunk()?).into()", "(*bytes.first()?).into()"),
    ("elements: Uint16 is read as Int16", KINDS, "u16::from_ne_bytes(*bytes.first_chunk()?).into()", "i16::from_ne_bytes(*bytes.first_chunk()?).into()"),
    ("elements: a half always goes up", ENGINE + "builtins/number/conversions.rs", "Some(Ordering::Equal) => below % 2 == 1", "Some(Ordering::Equal) => true"),
    ("elements: Infinity and NaN are names", OBJECT, " | b'I' | b'N'", ""),
    ("elements: -0 and -1 are names", OBJECT, "b'0'..=b'9' | b'-' |", "b'0'..=b'9' |"),
    ("super[key] = value", SIMPLE, "let done = receiver == object\n", "let done = (receiver | 1) != 0\n"),
    ("a sort takes only pairs of one form", BUILTIN, """            JsVariant::Integer32(_) | JsVariant::Float64(_),
            JsVariant::Integer32(_) | JsVariant::Float64(_),
""", """            JsVariant::Float64(_),
            JsVariant::Float64(_),
"""),
    ("a sort takes the first for NaN", BUILTIN, "                x.as_number().unwrap_or(f64::NAN),\n", "                x.as_number().filter(|n| *n != 7.0).unwrap_or(f64::NAN),\n"),
    ("0 / -5 is 0", OPS, """                x.checked_div(y)
                    // `0 / -N` is `-0.0`.
                    .filter(|div| y * div == x && (x != 0 || y > 0))
""", """                x.checked_div(y)
                    .filter(|div| y * div == x)
"""),
    ("the smallest integer % -1 overflows", OPS, "            return Some(match x.wrapping_rem(y) {\n", "            return Some(match x % y {\n"),
    ("powi for two integers", OPS, "                    .map_or_else(|| Self::new(f64::from(x).powf(f64::from(y))), Self::new),\n            );\n", "                    .map_or_else(|| Self::new(f64::from(x).powi(y)), Self::new),\n            );\n"),
    ("the smallest integer stays negative", OPS, ".map_or_else(|| Self::new(-f64::from(num)), Self::new),", ".map_or_else(|| Self::new(f64::from(num)), Self::new),"),
]  # fmt: skip
