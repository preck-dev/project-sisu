#!/usr/bin/env python3

# Copyright (c) Preck.Dev
#
# This Source Code Form is subject to the terms of the Mozilla Public
# License, v. 2.0. If a copy of the MPL was not distributed with this
# file, You can obtain one at https://mozilla.org/MPL/2.0/.

"""What array patterns, for-in loops and reads without a cache cost at real sites (issue 2426).

Usage: iterator_time.py SYMBOLS VISITS_DIR ENGINE POSITION[,POSITION...]
       iterator_time.py --counts COUNTS_DIR...

The first form adds up the samples of visits (POSITION-ENGINE-ROUND.json.gz of until_usable.py) by the opcode that
was running: the innermost handler on the stack, with everything below it, built-ins and collections too. Boa has
opcodes of its own for array patterns (IteratorNextKeep, IteratorValueKeep), so they are told from loops by name.
The second form prints how often these opcodes ran, from the folders of count_by_function.py, over all threads.
"""

import collections
import re
import sys
from pathlib import Path

HERE = Path(__file__).resolve().parent
sys.path[:0] = [str(HERE), str(HERE.parent / "replay"), str(HERE.parent / "pages")]
import causes  # noqa: E402
import opcode_time  # noqa: E402

PATTERNS = ("IteratorNextKeep", "IteratorValueKeep")
SHARED = ("GetIterator", "IteratorReturn", "IteratorDone", "IteratorToArray", "MaybeException")
LOOPS = ("IteratorNext", "IteratorValue")
# Below IteratorNext these stand for a for-in loop: it collects the keys of the object and of its prototypes.
FOR_IN = (
    "boa_string::JsString, ()",
    "own_property_keys",
    "get_own_property",
    "VecDeque<boa_string::JsString>",
    "PrototypeWalk",
)
FOR_IN_NEXT, ARRAY_NEXT, REST = "next: for-in", "next: array", "next: rest"
UNCACHED = "running: a read by name that no cache answers"


def kind_of_next(called: list[str]) -> str:
    """Which iterator IteratorNext asked. What stands in its own code alone cannot be told: the rest."""
    below = called[: next(i for i, name in enumerate(called) if opcode_time.HANDLER.search(name))]
    if any("ArrayIterator" in name for name in below):
        return ARRAY_NEXT
    return FOR_IN_NEXT if any(part in name for part in FOR_IN for name in below) else REST


def times(symbols_path: str, folder: str, engine: str, positions: list[str]) -> None:
    symbols = causes.Symbols(symbols_path)
    snake = {re.sub(r"(?<!^)(?=[A-Z])", "_", n).lower(): n for n in (*PATTERNS, *SHARED, *LOOPS)}
    total = collections.Counter()
    names = (*PATTERNS, *SHARED, *LOOPS, FOR_IN_NEXT, ARRAY_NEXT, REST, UNCACHED, "all")
    print("seconds of the page's thread until the page can be used, means of the visits")
    print("position visits " + " ".join(f"{n if n != UNCACHED else 'read,no cache':>17}" for n in names))
    for position in positions:
        paths = sorted(Path(folder).glob(f"{int(position):03}-{engine}-*.json.gz"))
        spent = collections.Counter()
        for path in paths:
            frames, each = opcode_time.samples(str(path))
            each /= len(paths)
            for stack in frames:
                called = [
                    symbols.name(a - (1 if i else 0)) if "servoshell" in m else "lib " + m.rsplit("/", 1)[-1]
                    for i, (m, a) in enumerate(stack)
                ]
                spent["all"] += each
                if causes.step_of_boa(causes.of_boa(called)[0], called) == UNCACHED:
                    spent[UNCACHED] += each
                found = next((m[1] for name in called if (m := opcode_time.HANDLER.search(name))), None)
                if found:
                    spent[snake.get(found, found)] += each
                if found == "iterator_next":
                    spent[kind_of_next(called)] += each
        total.update(spent)
        print(f"{position:>8} {len(paths):6} " + " ".join(f"{spent[n]:17.3f}" for n in names))
    print(f"{'sum':>8} {'':6} " + " ".join(f"{total[n]:17.3f}" for n in names))


def counts(folders: list[str]) -> None:
    names = (*PATTERNS, *SHARED, *LOOPS, "CreateForInIterator", "GetPropertyByName")
    print("counts " + " ".join(f"{n:>19}" for n in names))
    for folder in folders:
        ran = collections.Counter()
        for path in Path(folder).glob("*.tsv"):
            head, *lines = path.read_text().splitlines()
            opcodes = {int(i): name for i, name, _ in (cell.split(":") for cell in head.split("\t")[1:])}
            for line in lines:
                for step in opcode_time.Function(line).ran:
                    for k, n in step.items():
                        ran[opcodes[k]] += n
        print(f"{Path(folder).name:6} " + " ".join(f"{ran[n]:19,}" for n in names))


if __name__ == "__main__":
    if sys.argv[1] == "--counts":
        counts(sys.argv[2:])
    else:
        times(*sys.argv[1:4], sys.argv[4].split(","))
