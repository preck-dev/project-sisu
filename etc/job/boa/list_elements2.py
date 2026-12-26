# Copyright (c) Preck.Dev
#
# This Source Code Form is subject to the terms of the Mozilla Public
# License, v. 2.0. If a copy of the MPL was not distributed with this
# file, You can obtain one at https://mozilla.org/MPL/2.0/.

"""Mutants of the topic typed-elements that the first list missed (issue #561)."""

FEATURES = "boa_engine/annex-b,boa_engine/float16,boa_engine/intl_bundled,boa_engine/xsum"
TESTS = [["-p", "boa_engine", "--features", FEATURES, "--lib", "--", "typed_array", "conversions"]]
ENGINE = "core/engine/src/"
SIMPLE = ENGINE + "vm/opcode/simple.rs"
BUILTIN = ENGINE + "builtins/typed_array/builtin.rs"

MUTANTS = [
    ("super[key] = value", SIMPLE, "let done = receiver == object\n", "let done = (receiver | 1) != 0\n"),
    ("a sort takes only pairs of one form", BUILTIN, """            JsVariant::Integer32(_) | JsVariant::Float64(_),
            JsVariant::Integer32(_) | JsVariant::Float64(_),
""", """            JsVariant::Float64(_),
            JsVariant::Float64(_),
"""),
    ("a sort takes the first for NaN", BUILTIN, "                x.as_number().unwrap_or(f64::NAN),\n", "                x.as_number().filter(|n| *n != 7.0).unwrap_or(f64::NAN),\n"),
]  # fmt: skip
