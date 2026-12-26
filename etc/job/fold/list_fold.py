# Copyright (c) Preck.Dev
#
# This Source Code Form is subject to the terms of the Mozilla Public
# License, v. 2.0. If a copy of the MPL was not distributed with this
# file, You can obtain one at https://mozilla.org/MPL/2.0/.

"""Mutants of the folding through parentheses (issue #2019)."""

FOLD = "core/engine/src/optimizer/pass/constant_folding.rs"
COMMA = "core/engine/src/bytecompiler/expression/binary.rs"
TESTS = [["-p", "boa_engine", "--features", "boa_engine/annex-b", "--lib", "folded_parentheses"]]
INNER = "PassAction::Replace(Literal::new(literal.kind().clone(), inner.span()).into())"
MUTANTS = [
    ("parentheses stay", FOLD, INNER, "PassAction::Keep"),
    ("what a logical operator leaves is a reference", FOLD, "            if !matches!(\n                expr,\n", "            if false && !matches!(\n                expr,\n"),
    ("a constant before a comma is loaded", COMMA, "if !matches!(binary.lhs().flatten(), Expression::Literal(_)) {", "if true {"),
    ("nothing before a comma is run", COMMA, "if !matches!(binary.lhs().flatten(), Expression::Literal(_)) {", "if false {"),
]
