# Copyright (c) Preck.Dev
#
# This Source Code Form is subject to the terms of the Mozilla Public
# License, v. 2.0. If a copy of the MPL was not distributed with this
# file, You can obtain one at https://mozilla.org/MPL/2.0/.

"""Fails when a route of an IPC router is made without a group and nobody has said why.

Usage: python3 etc/ci/check_router_groups.py [--self-test] [--list] [root of the checkout]

The router of the first process is one thread for every process. What it keeps of unfinished
messages is bounded for each group, and channels made without one share a group, so that one
process can hold up what the others are told (issue #1450). Every channel that a content process
writes into is therefore made in that process's group (`ProcessRecord::router_group`, the
`..._in_group` functions, `preck_broker::admit_callback`).

This reads the `.rs` files under components/, ports/ and preck/, outside comments and string
literals, for the ways of making a route without a group that `PATTERNS` names. components/script
is left out: it runs in content processes, whose routers only the first process writes into. Every
file and word that it finds has to have a line in etc/ci/router_groups_allowed.txt, with the number
of places and the reason why no content process writes into those channels. It exits with 1 when:

* a word is in a file that no line of the list covers, or more often than the line says: the channel
  gets a group, or the line says why it does not need one;
* it is there less often than the line says, or not at all: the list shrinks with the code.

It reads words: it does not see a route made by a function under another name, or inside a
dependency, and it cannot tell whether a reason is true. That is for the review.
"""

import os
import re
import sys

from check_one_door import code_of

HERE = os.path.dirname(os.path.abspath(__file__))
DEFAULT_ROOT = os.path.dirname(os.path.dirname(HERE))
ALLOWED = os.path.join("etc", "ci", "router_groups_allowed.txt")
DIRECTORIES = ("components", "ports", "preck")
LEFT_OUT = (os.path.join("components", "script") + os.sep,)

# A turbofish or the arguments of a type, at most three deep.
GENERICS = r"<(?:[^<>;{}]|<(?:[^<>;{}]|<[^<>;{}]*>)*>)*>"
# What may stand between a type and `::new`: `::<T>`, or `<T>>` in `<Type<T>>::new`.
BETWEEN = r"(?:\s*(?:::)?\s*" + GENERICS + r")?(?:\s*>)?\s*::\s*"
# Another name for one of the two types, by `type` or by `use .. as`. Not an associated type, which
# is indented.
ALIAS = re.compile(
    r"^(?:pub(?:\([^)]*\))?\s+)?type\s+(\w+)[^=;{}]*=\s*(?:\w+\s*::\s*)*(GenericCallback|GenericReceiverSet)\b"
    r"|\b(GenericCallback|GenericReceiverSet)\s+as\s+(\w+)",
    re.MULTILINE,
)

# The word that the list names, and what counts as it. A definition (`fn set_callback`) does not.
PATTERNS = {
    "add_typed_route": r"\badd_typed_route\b",
    "add_typed_one_shot_route": r"\badd_typed_one_shot_route\b",
    "add_route": r"\badd_route\b",
    "route_ipc_receiver_to": r"\broute_ipc_receiver_to\w*",
    "route_preserving_errors": r"\broute_preserving_errors\b",
    "GenericCallback::new": r"\bGenericCallback" + BETWEEN + r"new\b",
    "set_callback": r"\.\s*set_callback\b",
    "ReceiverSet::new": r"ReceiverSet" + BETWEEN + r"(?:new|default)\b",
    "create_ipc_receiver_set": r"\bcreate_ipc_receiver_set\s*(?:::\s*" + GENERICS + r"\s*)?\(",
    "Group::default": r"\b(?:Router)?Group\s*::\s*default\b",
}
MATCHERS = {word: re.compile(r"(?<!fn )(?:" + pattern + ")") for word, pattern in PATTERNS.items()}


def aliases_in(text: str) -> dict[str, str]:
    """The other names that a Rust source text gives to the two types, as name and type."""
    return {match[1] or match[4]: match[2] or match[3] for match in ALIAS.finditer(code_of(text))}


def uses_in(text: str, aliases: dict[str, str] | None = None) -> dict[str, list[int]]:
    """The line numbers of every word that a Rust source text uses."""
    code = code_of(text)
    for name, kind in (aliases or {}).items():
        code = re.sub(rf"\b{name}\b(?=\s*(?:::|<))", kind, code)
    found = {}
    for word, matcher in MATCHERS.items():
        lines = [code.count("\n", 0, match.start()) + 1 for match in matcher.finditer(code)]
        if lines:
            found[word] = lines
    return found


def read_allowed(text: str) -> dict[tuple[str, str], int]:
    """The lines of the list, `file | word | number | reason`, as (file, word) and number."""
    allowed = {}
    for number, line in enumerate(text.splitlines(), 1):
        if not line.strip() or line.startswith("#"):
            continue
        parts = [part.strip() for part in line.split("|", 3)]
        if len(parts) != 4 or parts[1] not in PATTERNS or not parts[2].isdigit() or not parts[3]:
            raise SystemExit(f"{ALLOWED}:{number}: expected `file | word | number | reason`")
        allowed[(parts[0], parts[1])] = int(parts[2])
    return allowed


def problems_of(found: dict[tuple[str, str], list[int]], allowed: dict[tuple[str, str], int]) -> list[str]:
    problems = []
    for file, word in sorted(found.keys() | allowed.keys()):
        lines = found.get((file, word), [])
        expected = allowed.get((file, word), 0)
        if len(lines) > expected:
            where = ", ".join(map(str, lines))
            problems.append(
                f"{file}: `{word}` in line {where} ({len(lines)}, the list allows {expected}): a channel "
                f"that a content process writes into is made in its group; for another, say why in {ALLOWED}"
            )
        elif len(lines) < expected:
            problems.append(f"{ALLOWED}: {file} | {word}: says {expected}, there are {len(lines)}")
    return problems


def scan(root: str) -> dict[tuple[str, str], list[int]]:
    sources = {}
    for directory in DIRECTORIES:
        for path, directories, files in os.walk(os.path.join(root, directory)):
            directories[:] = [name for name in directories if name not in ("tests", "target")]
            for name in files:
                relative = os.path.relpath(os.path.join(path, name), root)
                if not name.endswith(".rs") or relative.startswith(LEFT_OUT):
                    continue
                with open(os.path.join(path, name), encoding="utf-8") as source:
                    sources[relative.replace(os.sep, "/")] = source.read()
    aliases = {}
    for text in sources.values():
        if "GenericCallback" in text or "GenericReceiverSet" in text:
            aliases.update(aliases_in(text))
    found = {}
    for relative, text in sources.items():
        for word, lines in uses_in(text, aliases).items():
            found[(relative, word)] = lines
    return found


def self_test() -> None:
    planted = """
    // ROUTER.add_typed_route(receiver, handler);
    let text = "GenericCallback::new(";
    ROUTER.add_typed_route(receiver, handler);
    ROUTER.add_typed_route_in_group(receiver, group, handler);
    let callback = GenericCallback::new(move |_| {});
    let other = GenericCallback::new_in_group(group, move |_| {});
    let routed = receiver.route_preserving_errors();
    pub fn route_preserving_errors(self) {}
    setter.set_callback(handler);
    setter.set_callback_in_group(group, handler);
    """
    found = uses_in(planted)
    assert found == {
        "add_typed_route": [4],
        "GenericCallback::new": [6],
        "route_preserving_errors": [8],
        "set_callback": [10],
    }, found
    others = """
    GenericCallback::<u32>::new(handler);
    GenericCallback::<Result<u32, ()>>::new(handler);
    <GenericCallback<u32>>::new(handler);
    GenericReceiverSet::<u32>::new();
    GenericReceiverSet::default();
    create_ipc_receiver_set();
    create_ipc_receiver_set::<u32>();
    Handle::new(handler);
    GenericCallback::<u32>::new_in_group(group, handler);
    pub fn create_ipc_receiver_set<T>() {}
    use crate::create_ipc_receiver_set;
    fn takes(callback: GenericCallback<u32>) -> Vec<u8> { Vec::<u8>::new() }
    """
    aliases = aliases_in(
        "pub type Handle = GenericCallback<Operation>;\nuse a::GenericReceiverSet as Set;\n"
        "    type Value = GenericCallback<T>;"
    )
    assert aliases == {"Handle": "GenericCallback", "Set": "GenericReceiverSet"}, aliases
    found = uses_in(others, aliases)
    assert found == {
        "GenericCallback::new": [2, 3, 4, 9],
        "ReceiverSet::new": [5, 6],
        "create_ipc_receiver_set": [7, 8],
    }, found
    assert uses_in("Set::<u32>::new();", aliases) == {"ReceiverSet::new": [1]}
    key = ("a.rs", "add_typed_route")
    assert problems_of({key: [4]}, {}), "a route that no line covers is reported"
    assert problems_of({key: [4, 9]}, {key: 1}), "one more than the line says is reported"
    assert problems_of({}, {key: 1}), "a line that covers nothing is reported"
    assert not problems_of({key: [4]}, {key: 1})


def main(arguments: list[str]) -> int:
    if "--self-test" in arguments:
        self_test()
        print("check_router_groups: self-test passed")
        return 0
    listing = "--list" in arguments
    rest = [argument for argument in arguments if not argument.startswith("--")]
    root = rest[0] if rest else DEFAULT_ROOT
    found = scan(root)
    if listing:
        for (file, word), lines in sorted(found.items()):
            print(f"{file} | {word} | {len(lines)} | lines {lines}")
        return 0
    with open(os.path.join(root, ALLOWED), encoding="utf-8") as allowed:
        problems = problems_of(found, read_allowed(allowed.read()))
    for problem in problems:
        print(problem)
    if problems:
        return 1
    print(f"check_router_groups: {len(found)} uses of a file and a word, all accounted for")
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
