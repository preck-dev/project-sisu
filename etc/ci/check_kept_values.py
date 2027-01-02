# Copyright (c) Preck.Dev
#
# This Source Code Form is subject to the terms of the Mozilla Public
# License, v. 2.0. If a copy of the MPL was not distributed with this
# file, You can obtain one at https://mozilla.org/MPL/2.0/.

"""Fails when a DOM type gets a new field that keeps a bare value of a script (issue #2752).

Usage: python3 etc/ci/check_kept_values.py [--self-test] [--list] [root of the checkout]

A DOM object is shared by the page and the scripts of an extension, which run in a world of their
own. An object that one of them gave to it must not be handed to the other: its constructor leads
to the global object of its own world (docs/design/extensions.md, row 2 of section 2.3). A field of
the type `KeptValue` (components/script/dom/bindings/keptvalue.rs) remembers the world of its value
and gives another world a clone or `null`. A field of the type `Heap<JSVal>` gives it to everybody.

This reads the `.rs` files under components/script, outside comments and literals, for the fields of
a `struct` or `union` and the variants of an `enum` whose type names `Heap<JSVal>`, in a box, an
option or a list too. Each has to have a line `file | type.field` in etc/ci/kept_values_allowed.txt,
which holds the fields that were there before the type was. It exits with 1 when a field has no line,
and when a line has no field: the list shrinks with the code.

It does not see `Heap<*mut JSObject>`, a field that a macro makes, a type of another name for
`Heap<JSVal>`, or a function that a DOM object keeps (a callback).
"""

import os
import re
import sys

from check_one_door import code_of

HERE = os.path.dirname(os.path.abspath(__file__))
DEFAULT_ROOT = os.path.dirname(os.path.dirname(HERE))
ALLOWED = "etc/ci/kept_values_allowed.txt"
DIRECTORY = "components/script"
# The type itself.
THE_TYPE = "components/script/dom/bindings/keptvalue.rs"

ITEM = re.compile(r"\b(?:struct|union|enum)\s+(\w+)")
BARE = re.compile(r"\bHeap\s*<\s*(?:\w+\s*::\s*)*JSVal\s*>")
# What stands before the name of a field or variant: attributes and the visibility.
BEFORE_NAME = re.compile(r"\s*(?:#\s*\[(?:[^\[\]]|\[[^\[\]]*\])*\]\s*)*(?:pub\b\s*(?:\([^)]*\)\s*)?)?")
OPENING = "([{<"
CLOSING = ")]}>"


def end_of_group(code: str, start: int) -> int:
    """The position after the bracket that closes the one at `start`. The `>` of an arrow closes nothing."""
    depth = 0
    for position in range(start, len(code)):
        if code[position] in OPENING:
            depth += 1
        elif code[position] in CLOSING and code[position - 1 : position + 1] not in ("->", "=>"):
            depth -= 1
            if not depth:
                return position + 1
    return len(code)


def parts_of(body: str) -> list[str]:
    """The text between the commas that are in no bracket."""
    parts = []
    start = position = 0
    while position < len(body):
        if body[position] in OPENING:
            position = end_of_group(body, position)
            continue
        if body[position] == ",":
            parts.append(body[start:position])
            start = position + 1
        position += 1
    return [*parts, body[start:]]


def fields_in(text: str) -> list[str]:
    """`type.field` for each field or variant of a Rust source text that keeps a bare value; a field without a name
    has its number."""
    code = code_of(text)
    found = []
    for item in ITEM.finditer(code):
        # To the body, over the generics and a `where`.
        position = item.end()
        while position < len(code) and code[position] not in "{(;":
            position = end_of_group(code, position) if code[position] in "<[" else position + 1
        if position == len(code) or code[position] == ";":
            continue
        body = code[position + 1 : end_of_group(code, position) - 1]
        for number, part in enumerate(parts_of(body)):
            if not BARE.search(part):
                continue
            before = BEFORE_NAME.match(part)
            name = re.compile(r"\w+").match(part, before.end() if before else 0)
            named = code[position] == "{" and name
            found.append(f"{item[1]}.{name[0] if named else number}")
    return found


def read_allowed(text: str) -> list[str]:
    """The lines of the list, `file | type.field`."""
    allowed = []
    for number, line in enumerate(text.splitlines(), 1):
        if not line.strip() or line.startswith("#"):
            continue
        if not re.fullmatch(r"\S+\.rs \| \w+\.\w+", line):
            raise SystemExit(f"{ALLOWED}:{number}: expected `file | type.field`")
        allowed.append(line)
    if allowed != sorted(set(allowed)):
        raise SystemExit(f"{ALLOWED}: the lines are not in order, or one is there twice")
    return allowed


def problems_of(found: list[str], allowed: list[str]) -> list[str]:
    new = [
        f"{line}: keeps a bare value of a script, which every world of a page would be given: "
        f"use `KeptValue` ({THE_TYPE})"
        for line in sorted(set(found) - set(allowed))
    ]
    gone = [
        f"{ALLOWED}: no such field any more, take the line out: {line}" for line in sorted(set(allowed) - set(found))
    ]
    return new + gone


def scan(root: str) -> list[str]:
    found = []
    for path, _directories, files in os.walk(os.path.join(root, DIRECTORY)):
        for name in files:
            relative = os.path.relpath(os.path.join(path, name), root).replace(os.sep, "/")
            if not name.endswith(".rs") or relative == THE_TYPE:
                continue
            with open(os.path.join(path, name), encoding="utf-8") as source:
                found += [f"{relative} | {field}" for field in fields_in(source.read())]
    return sorted(found)


def self_test() -> None:
    planted = """
    // struct Comment { a: Heap<JSVal> }
    const TEXT: &str = "struct Literal { a: Heap<JSVal> }";
    #[dom_struct]
    pub(crate) struct Event<T: Fn(u32) -> u32, const N: usize> where T: Copy {
        event: Event,
        #[ignore_malloc_size_of = "mozjs"]
        #[cfg(any(a, b))]
        pub(crate) detail: Heap<JSVal>,
        map: HashMap<u32, Box<Heap<JSVal>>>,
        kept: KeptValue,
        object: Heap<*mut JSObject>,
        last: DomRefCell<Option<Heap<js::jsval::JSVal>>>
    }
    struct Tuple(u32, pub(crate) RootedTraceableBox<Heap<JSVal>>);
    struct Empty;
    enum Result {
        None,
        Buffer(#[ignore_malloc_size_of = "mozjs"] Heap<JSVal>),
        Named { value: Heap<JSVal> },
    }
    fn f(value: &Heap<JSVal>) -> Box<Heap<JSVal>> { let a: Heap<JSVal> = Heap::default(); }
    """
    found = fields_in(planted)
    assert found == ["Event.detail", "Event.map", "Event.last", "Tuple.1", "Result.Buffer", "Result.Named"], found
    assert problems_of(["a.rs | A.b"], []), "a field without a line is reported"
    assert problems_of([], ["a.rs | A.b"]), "a line without a field is reported"
    assert not problems_of(["a.rs | A.b"], ["a.rs | A.b"])
    assert read_allowed("# a comment\n\na.rs | A.b\n") == ["a.rs | A.b"]
    for wrong in ("a.rs | A", "b.rs | A.b\na.rs | A.b", "a.rs | A.b\na.rs | A.b"):
        try:
            read_allowed(wrong)
        except SystemExit:
            continue
        raise AssertionError(f"the list is taken as it is: {wrong}")


def main(arguments: list[str]) -> int:
    if "--self-test" in arguments:
        self_test()
        print("check_kept_values: self-test passed")
        return 0
    rest = [argument for argument in arguments if not argument.startswith("--")]
    root = rest[0] if rest else DEFAULT_ROOT
    found = scan(root)
    if "--list" in arguments:
        print("\n".join(found))
        return 0
    with open(os.path.join(root, ALLOWED), encoding="utf-8") as allowed:
        problems = problems_of(found, read_allowed(allowed.read()))
    for problem in problems:
        print(problem)
    if problems:
        return 1
    print(f"check_kept_values: {len(found)} old fields keep a bare value, and no new one")
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
