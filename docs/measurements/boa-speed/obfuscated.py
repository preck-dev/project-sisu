# Copyright (c) Preck.Dev
#
# This Source Code Form is subject to the terms of the Mozilla Public
# License, v. 2.0. If a copy of the MPL was not distributed with this
# file, You can obtain one at https://mozilla.org/MPL/2.0/.

"""Writes the script that is timed: what an obfuscator makes of small functions, written by us."""

import random
import sys
from collections.abc import Callable

random.seed(2019)


def hidden(value: int, depth: int = 4) -> str:
    """The number as a sum that has to be computed: 5 may become `1200 ^ (3400 ^ (2557 | 0))`."""
    if depth == 0:
        return f"{value} | 0"
    other = random.randrange(1000, 65536)
    return f"{other} ^ ({hidden(value ^ other, depth - 1)})"


def plain(value: int) -> str:
    return str(value)


def program(number: Callable[[int], str]) -> str:
    # A call by way of a function that picks one of three equal ways, by a number.
    ways = [733029, 291847, 915563]
    offset = 48611
    cases = " ".join(f"case {number(way)}: return work(left, right);" for way in ways)
    pick = f"function pick(work, left, right, key) {{ switch (key + ({number(offset)})) {{ {cases} }} }}"
    chosen = ways[2] - offset
    # Steps whose order stands in a text.
    first = 9312
    steps = [
        "a = (a + i) | 0",
        "a ^= i << 3",
        "i++",
        "a = a + 7 | 0",
        "if (i > 20) return a",
        "a = a - i | 0",
        "a ^= 99",
        "at = 0",
    ]
    order = "".join(chr(first + n) for n in range(len(steps)))
    cases = " ".join(f"case {number(first + n)}: {step}; continue;" for n, step in enumerate(steps))
    machine = (
        "function machine(a) { var i = 0, at = 0; "
        f"for (;;) {{ switch (order.charCodeAt(at++)) {{ {cases} }} break; }} }}"
    )
    # A round of mixing with masks and shifts.
    zero, rounds, left, right, mask, none, step = (f"({number(n)})" for n in (0, 32, 4, 5, 255, 0, 40503))
    mix = (
        f"function mix(a, b) {{ for (var i = {zero}; i < {rounds}; i++) "
        f"{{ a = (a << {left} ^ b >>> {right}) + ({mask} & i) | {none}; b = b + {step} ^ a; }} return a ^ b; }}"
    )
    return f"""(function () {{
var order = {order!r};
function add(a, b) {{ return a + b | 0; }}
{pick}
{machine}
{mix}
return {{
    calls: function () {{ var s = 0; for (var i = 0; i < 300000; i++) s = pick(add, s, i, {chosen}); return s; }},
    steps: function () {{ var s = 0; for (var i = 0; i < 4000; i++) s = machine(s); return s; }},
    mixing: function () {{ var s = 1; for (var i = 0; i < 12000; i++) s = mix(s, i); return s; }},
}};
}})()"""


print("""// Written by obfuscated.py: small functions as an obfuscator leaves them, and the same with plain numbers.
if (typeof console === "undefined") globalThis.console = { log: print };
function time(name, f) {
    var best = Infinity, result;
    for (var round = 0; round < 5; round++) {
        var start = Date.now();
        result = f();
        best = Math.min(best, Date.now() - start);
    }
    console.log(name + " " + best + " ms " + result);
}""")
for name, number in (("hidden", hidden), ("plain", plain)):
    print(f"var {name} = {program(number)};")
for kind in ("calls", "steps", "mixing"):
    for name in ("hidden", "plain"):
        print(f'time("{kind} {name}", {name}.{kind});')
sys.stdout.flush()
