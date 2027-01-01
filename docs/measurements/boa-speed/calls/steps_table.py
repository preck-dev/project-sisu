#!/usr/bin/env python3

# Copyright (c) Preck.Dev
#
# This Source Code Form is subject to the terms of the Mozilla Public
# License, v. 2.0. If a copy of the MPL was not distributed with this
# file, You can obtain one at https://mozilla.org/MPL/2.0/.

"""steps_table.py PROGRAM KERNEL CYCLES EMPTY_CYCLES: the steps of a call, in instructions and cycles for one round.

Reads from the working directory ins-KERNEL.txt, the addresses of 20 rounds (steps.py with ADDRESSES), and at-KERNEL.txt,
the samples (cycles_at.py), for KERNEL and for `empty`. CYCLES are those of one round (counts.py). The loop itself
(`empty`) is taken off place by place. Each place of the source goes to the first step whose pattern it matches.

The patterns hold line numbers of the fork at dab28f42d. With another commit the steps come out wrong, without an error.
"""

import collections
import re
import subprocess
import sys

STEPS = (
    (
        "Leaving the loop for a handler and coming back (3 times)",
        r"^(run|handle_\w+|resolve).*(vm/opcode/mod\.rs|vm/mod\.rs:(1203|121[78]|\?) |simple\.rs:(50|52|59) )",
    ),
    (
        "Finding the function: `GetName`",
        r"^run.*(environments/runtime|vm/code_block\.rs|simple\.rs:(259|26\d|310|364) |gc_box|gc/src)",
    ),
    (
        "Interrupt and the two limits",
        r"check_runtime_limits|check_interrupt|context/mod\.rs:776|function/mod\.rs:1117 ",
    ),
    (
        "Is it a function, and which kind",
        r"^(handle_call).*(jsobject|internal_methods|mod\.rs:37\d|opcode/call|nan_boxed)|^function_call.*(cell\.rs|vtable\.rs|gc\.rs:259|jsobject|function/mod\.rs:(1108|111\d|112\d|113\d) |code_block\.rs|function/mod\.rs:78 )|^JsString",
    ),
    (
        "Counting code, realm, script, environments up",
        r"^clone |^function_call.*(gc_header|function/mod\.rs:(114\d|115\d) |lib\.rs|gc\.rs|vm/mod\.rs:\? )|^handle_call.*gc_header",
    ),
    (
        "Making the frame and moving it to its place",
        r"^push_frame.*(vm/mod\.rs:(739|74\d|759|76\d|\?) |call_frame|gc\.rs|nan_boxed)|^function_call.*(function/mod\.rs:(116\d|117\d|1185|1242) |call_frame)",
    ),
    ("`undefined` into the registers", r"^push_frame.*vm/mod\.rs:75\d "),
    (
        "`this` of sloppy code",
        r"^(get_this|set_this)|&str>|^function_call.*(function/mod\.rs:(119\d|120\d) |vm/mod\.rs:(259|724) |nan_boxed)",
    ),
    (
        "Dropping `this`, function, arguments and registers",
        r"^drop_pointer|^handle_return .*(vm/mod\.rs:(241|1043|1042) |nan_boxed)",
    ),
    ("Dropping the frame", r"^CallFrame>|^handle_return .*(vm/mod\.rs:79\d |environments)"),
    ("The result, from the register over the accumulator to the caller's", r"^handle_return_from|^handle_return .*"),
    ("Pushing `this`, function and argument; reading the argument", r"^run "),
)


def read(kernel: str, cycles: float) -> dict:
    instructions = collections.Counter(line.strip() for line in open(f"ins-{kernel}.txt"))
    samples = collections.Counter()
    for line in open(f"at-{kernel}.txt"):
        address, number = line.split()
        samples[address] += int(number)
    everything = sorted(set(instructions) | set(samples))
    text = subprocess.run(
        ["addr2line", "-Cifae", program], input="\n".join(everything), capture_output=True, text=True
    ).stdout
    chains, current = {}, None
    for line in text.splitlines():
        if re.fullmatch(r"0x[0-9a-f]+", line):
            current = chains.setdefault(line[2:].lstrip("0"), [])
        else:
            current.append(line)
    total = sum(samples.values())
    table = collections.defaultdict(lambda: [0.0, 0.0])
    for address in everything:
        chain = chains[address.lstrip("0")]
        pairs = list(zip(chain[::2], chain[1::2]))
        place = next(
            (
                re.sub(r".*/core/(engine/src/)?", "", at)
                for _, at in pairs
                if "/core/engine/src/" in at or "/core/gc/src/" in at
            ),
            "?",
        )
        place = re.sub(r" \(discriminator \d+\)", "", place)
        outer = pairs[-1][0].split("::")[-1]
        table[f"{outer} {place} "][0] += instructions[address] / 20
        table[f"{outer} {place} "][1] += samples[address] / total * cycles
    return table


program, kernel = sys.argv[1], sys.argv[2]
call, empty = read(kernel, float(sys.argv[3])), read("empty", float(sys.argv[4]))
result, left = collections.defaultdict(lambda: [0.0, 0.0]), []
for key in set(call) | set(empty):
    i, c = (
        (call[key][n] - (empty[key][n] if key in empty else 0) for n in (0, 1))
        if key in call
        else (-empty[key][0], -empty[key][1])
    )
    step = next((name for name, pattern in STEPS if re.search(pattern, key)), "?")
    if step == "?":
        left.append((c, i, key))
    result[step][0] += i
    result[step][1] += c
for name in [*(s[0] for s in STEPS), "?"]:
    i, c = result[name]
    print(f"{i:7.0f} {c:7.1f}  {name}")
print(f"{sum(v[0] for v in result.values()):7.0f} {sum(v[1] for v in result.values()):7.1f}  all")
for c, i, key in sorted(left, reverse=True)[:12]:
    print("   left:", round(i, 1), round(c, 1), key)
