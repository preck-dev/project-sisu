#!/usr/bin/env python3

# Copyright (c) Preck.Dev
#
# This Source Code Form is subject to the terms of the Mozilla Public
# License, v. 2.0. If a copy of the MPL was not distributed with this
# file, You can obtain one at https://mozilla.org/MPL/2.0/.

"""Which share of a visit's opcodes runs in functions that could be a WebAssembly-like function.

Usage: shapes.py NAME=COUNTS_FOLDER...

COUNTS_FOLDER is what a browser with ../heat/count_by_function.py wrote; the thread with the most opcodes is taken. Only
functions with more than 100 calls and rounds of loops behind them count as hot. A function is put into the first
shape that holds 99 % of the opcodes that it RAN (what it could do besides is not looked at):

numbers    numbers, tests, jumps, moves, elements by key, variables of outer functions; names of properties up to 5 %
by name    the same with any number of reads and writes of properties by name
calls      the same with calls
the rest   makes objects, functions or texts, goes through iterators, throws, ...

Of each shape the second figure is the part in functions that run 1,000 opcodes or more for each call: a way in and out
with the values copied costs as much as some hundred opcodes, so a shorter function gains little by itself. Functions that
call each other and are handed over together pay no way between them: groups.py counts that.

The kinds of the values are not known: `a[i]` may be a name in an object and `+` may join texts. So each share is the
most that lies in such functions, not what a compiler would save. Time: each opcode has the price below, in nanoseconds, from the
replays of ../heat; calls with their frame, without what a built-in does.
"""

import collections
import sys
from pathlib import Path

NUMBERS = """StoreZero StoreOne StoreInt8 StoreInt16 StoreInt32 StoreFloat StoreDouble StoreNan StorePositiveInfinity
StoreNegativeInfinity StoreNull StoreTrue StoreFalse StoreUndefined StoreLiteral Add Sub Div Mul Mod Pow ShiftRight ShiftLeft
UnsignedShiftRight BitOr BitAnd BitXor BitNot Eq StrictEq NotEq StrictNotEq GreaterThan GreaterThanOrEq LessThan LessThanOrEq
LogicalAnd LogicalOr Coalesce LogicalNot Pos Neg Inc Dec Jump JumpIfTrue JumpIfFalse JumpIfNotUndefined JumpIfNullOrUndefined
JumpIfNotLessThan JumpIfNotLessThanOrEqual JumpIfNotGreaterThan JumpIfNotGreaterThanOrEqual JumpIfNotEqual JumpTable Case
SwitchTable Move PopIntoRegister PushFromRegister PushTemporary Pop SetAccumulator SetRegisterFromAccumulator CheckReturn
Return ReturnFrom AddInt SubInt BitAndInt ShiftLeftInt ShiftRightInt UnsignedShiftRightInt IncrementLoopIteration GetArgument
TypeOf This""".split()
ELEMENTS = "GetPropertyByValue GetPropertyByValuePush SetPropertyByValue GetLengthProperty".split()
OUTER = "GetName GetNameGlobal GetLocator GetNameAndLocator SetName SetNameByLocator SetVarName PutLexicalValue".split()
BY_NAME = "GetPropertyByName SetPropertyByName GetMethod".split()
CALLS = ["Call"]
PRICE = {
    **dict.fromkeys(NUMBERS, 3.5),
    **dict.fromkeys(ELEMENTS, 10.0),
    **dict.fromkeys(OUTER, 14.0),
    **dict.fromkeys(BY_NAME, 14.0),
    "Call": 65.0,
}
OTHER = 60.0  # makes something, or goes a long way
SHAPES = ("numbers", "by name", "calls", "the rest")


def shape(ran: collections.Counter) -> str:
    whole = sum(ran.values())
    part = {
        name: sum(ran[o] for o in of) / whole
        for name, of in (("plain", NUMBERS + ELEMENTS + OUTER), ("name", BY_NAME), ("call", CALLS))
    }
    if part["plain"] + part["name"] >= 0.99:
        return "numbers" if part["name"] <= 0.05 else "by name"
    return "calls" if sum(part.values()) >= 0.99 else "the rest"


def read(folder: str) -> list[tuple[int, bool, collections.Counter]]:
    best = []
    for path in Path(folder).glob("*.tsv"):
        head, *lines = path.read_text(encoding="utf-8").splitlines()
        names = [cell.split(":")[1] for cell in head.split("\t")[1:]]
        rows = []
        for line in lines:
            calls, backs, _, *steps = line.split("\t")
            ran = collections.Counter()
            for cell in ",".join(steps).split(","):
                if cell:
                    number, count = cell.split(":")
                    ran[names[int(number)]] += int(count)
            if ran:
                rows.append((int(calls) + int(backs), sum(ran.values()) >= 1000 * max(1, int(calls)), ran))
        if sum(sum(r[2].values()) for r in rows) > sum(sum(r[2].values()) for r in best):
            best = rows
    return best


print(
    "share of the time of the opcodes, %",
    *(f"{s}, {p}" for s in SHAPES for p in ("all", "long")),
    "cold",
    "M opcodes",
    sep="\t",
)
for word in sys.argv[1:]:
    name, folder = word.split("=", 1)
    time, opcodes = collections.Counter(), 0
    for heat, long, ran in read(folder):
        cost = sum(n * PRICE.get(o, OTHER) for o, n in ran.items())
        kind = shape(ran) if heat > 100 else "cold"
        time[kind] += cost
        if long:
            time[kind, "long"] += cost
        opcodes += sum(ran.values())
    whole = sum(time[s] for s in (*SHAPES, "cold")) or 1
    cells = [time[key] for s in SHAPES for key in (s, (s, "long"))] + [time["cold"]]
    print(name, *(f"{100 * cell / whole:.1f}" for cell in cells), f"{opcodes / 1e6:.0f}", sep="\t")
