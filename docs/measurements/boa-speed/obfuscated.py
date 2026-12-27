# Copyright (c) Preck.Dev
#
# This Source Code Form is subject to the terms of the Mozilla Public
# License, v. 2.0. If a copy of the MPL was not distributed with this
# file, You can obtain one at https://mozilla.org/MPL/2.0/.

"""Writes the script that is timed: what an obfuscator makes of small functions, written by us."""

import random
import sys

random.seed(2019)


def hidden(value: int, depth: int = 3) -> str:
    """The number as a sum that has to be computed: `11347 ^ (678166 ^ 62310 ^ (0 | 23422) + (7 ^ 7))`."""
    if depth == 0:
        return f"(0 | {value}) + ({value} ^ {value})" if value >= 0 else str(value)
    other = random.randrange(1000, 65536)
    return f"{other} ^ ({hidden(value ^ other, depth - 1)})"


def plain(value: int) -> str:
    return str(value)


def program(number) -> str:
    # A call by way of a function that picks one of three equal ways, by a number.
    ways = [660854, 157700, 370245]
    wrapper = "function by(way, f, a, b) { var box; switch (box = [f], %s ^ way) { %s } }" % (
        number(3287),
        " ".join(f"case {number(way)}: return (0, box[{number(0)}])(a, b);" for way in ways),
    )
    chosen = ways[2] ^ 3287
    # Steps whose order stands in a text.
    first = 5249
    steps = ["a = (a + i) | 0", "a ^= i << 3", "i++", "a = a + 7 | 0", "if (i > 20) return a", "a = a - i | 0", "a ^= 99", "at = 0"]
    order = "".join(chr(first + n) for n in range(len(steps)))
    machine = "function machine(a) { var i = 0, at = 0; for (;;) { switch (order.charCodeAt(at++)) { %s } break; } }" % " ".join(
        f"case {number(first + n)}: {step}; continue;" for n, step in enumerate(steps)
    )
    # A round of mixing with masks and shifts.
    mix = "function mix(a, b) {{ for (var i = {}; i < {}; i++) {{ a = (a << {} ^ b >>> {}) + ({} & i) | {}; b = b + {} ^ a; }} return a ^ b; }}".format(
        *(f"({number(n)})" for n in (0, 32, 4, 5, 255, 0, 40503))
    )
    return f"""(function () {{
var order = {order!r};
function add(a, b) {{ return a + b | 0; }}
{wrapper}
{machine}
{mix}
return {{
    calls: function () {{ var s = 0; for (var i = 0; i < 300000; i++) s = by({chosen}, add, s, i); return s; }},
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
