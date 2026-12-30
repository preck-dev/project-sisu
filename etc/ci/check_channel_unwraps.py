# Copyright (c) Preck.Dev
#
# This Source Code Form is subject to the terms of the Mozilla Public
# License, v. 2.0. If a copy of the MPL was not distributed with this
# file, You can obtain one at https://mozilla.org/MPL/2.0/.

"""Fails when code of the first process panics if a channel cannot be made (issue #2399).

Usage: python3 etc/ci/check_channel_unwraps.py [--self-test] [--list] [root of the checkout]

A channel between processes takes file descriptors. When the first process has none left, making
one fails, and an `unwrap` there ends the whole browser. This reads the `.rs` files under
components/ and preck/, outside comments, string literals and items for tests, for a call that
makes a channel (`CALLS`) whose result is unwrapped: `unwrap`, `expect`, or `else { panic!(..) }`.

The crates in `CONTENT_ONLY` run in content processes, where only the one page ends. Every other
place has to have a line in etc/ci/channel_unwraps_allowed.txt, with the number of places and the
reason. It exits with 1 when there are more places than the list says, or fewer: the list shrinks
with the code.

It reads words: it does not see a result that is kept in a variable and unwrapped later, or a
function of another name that makes a channel and whose result is unwrapped.
"""

import os
import re
import sys

from check_one_door import code_of

HERE = os.path.dirname(os.path.abspath(__file__))
DEFAULT_ROOT = os.path.dirname(os.path.dirname(HERE))
ALLOWED = os.path.join("etc", "ci", "channel_unwraps_allowed.txt")
DIRECTORIES = ("components", "preck")
CONTENT_ONLY = (
    "components/layout/",
    "components/script/",
    "components/script_bindings/",
    "components/script_webgpu/",
    "preck/js/",
)
NOT_SHIPPED = ("tests", "test-support", "examples", "benches", "target")

GENERICS = r"(?:::\s*<(?:[^<>;{}]|<(?:[^<>;{}]|<[^<>;{}]*>)*>)*>\s*)?"
CALLS = re.compile(
    r"(?<!fn )(?:\b(?:channel|oneshot|webgl_channel|bytes_channel|new_blocking|new_in_group"
    r"|new_read_on_thread\w*|admit_paint_relay)\b"
    r"|\b(?:GenericCallback|IpcOneShotServer|IpcReceiverSet|GenericReceiverSet)\s*" + GENERICS + r"::\s*new\b)"
    r"\s*" + GENERICS + r"\("
)
METHOD = re.compile(r"\s*(?:\?\s*)*\.\s*(\w+)\s*" + GENERICS)
PANICS = re.compile(r"\b(?:panic|unreachable|todo)\s*!")
TEST_ITEM = re.compile(r"#\s*\[\s*(?:test\s*\]|cfg\s*\(\s*(?:all\s*\(\s*)?test\b)")


def end_of_group(code: str, start: int) -> int:
    """The position after the bracket that closes the one at `start`."""
    opening = code[start]
    closing = {"(": ")", "{": "}", "[": "]"}[opening]
    depth = 0
    for position in range(start, len(code)):
        if code[position] == opening:
            depth += 1
        elif code[position] == closing:
            depth -= 1
            if not depth:
                return position + 1
    return len(code)


def without_test_items(code: str) -> str:
    """The code with every item for tests blanked, with every line still on its own number."""
    position = 0
    while found := TEST_ITEM.search(code, position):
        end = end_of_group(code, code.index("[", found.start()))
        # To the item's body, or to the `;` of an item without one.
        while end < len(code) and code[end] not in "{;":
            end = end_of_group(code, end) if code[end] in "([" else end + 1
        if end < len(code):
            end = end_of_group(code, end) if code[end] == "{" else end + 1
        blank = re.sub(r"[^\n]", " ", code[found.start() : end])
        code = code[: found.start()] + blank + code[end:]
        position = end
    return code


def panics_after(code: str, end: int) -> bool:
    """Whether what follows the call that ends at `end` panics when there is no channel."""
    while method := METHOD.match(code, end):
        name = method[1]
        end = method.end()
        arguments = ""
        if end < len(code) and code[end] == "(":
            after = end_of_group(code, end)
            arguments = code[end:after]
            end = after
        if name in ("unwrap", "expect") or PANICS.search(arguments):
            return True
    otherwise = re.compile(r"\s*else\s*\{").match(code, end)
    return bool(otherwise and PANICS.search(code[otherwise.end() - 1 : end_of_group(code, otherwise.end() - 1)]))


def uses_in(text: str) -> list[int]:
    """The line numbers of the calls of a Rust source text that panic without a channel."""
    code = without_test_items(code_of(text))
    return [
        code.count("\n", 0, found.start()) + 1
        for found in CALLS.finditer(code)
        if panics_after(code, end_of_group(code, found.end() - 1))
    ]


def read_allowed(text: str) -> dict[str, int]:
    """The lines of the list, `file | number | reason`, as file and number."""
    allowed = {}
    for number, line in enumerate(text.splitlines(), 1):
        if not line.strip() or line.startswith("#"):
            continue
        parts = [part.strip() for part in line.split("|", 2)]
        if len(parts) != 3 or not parts[1].isdigit() or not parts[2]:
            raise SystemExit(f"{ALLOWED}:{number}: expected `file | number | reason`")
        allowed[parts[0]] = int(parts[1])
    return allowed


def problems_of(found: dict[str, list[int]], allowed: dict[str, int]) -> list[str]:
    problems = []
    for file in sorted(found.keys() | allowed.keys()):
        lines = found.get(file, [])
        expected = allowed.get(file, 0)
        if len(lines) > expected:
            where = ", ".join(map(str, lines))
            problems.append(
                f"{file}: a channel is unwrapped in line {where} ({len(lines)}, the list allows "
                f"{expected}): in the first process, fail the request, window or message and log "
                f"a line; for code that runs elsewhere or at the start, say why in {ALLOWED}"
            )
        elif len(lines) < expected:
            problems.append(f"{ALLOWED}: {file}: says {expected}, there are {len(lines)}")
    return problems


def scan(root: str) -> dict[str, list[int]]:
    found = {}
    for directory in DIRECTORIES:
        for path, directories, files in os.walk(os.path.join(root, directory)):
            directories[:] = [name for name in directories if name not in NOT_SHIPPED]
            for name in files:
                relative = os.path.relpath(os.path.join(path, name), root).replace(os.sep, "/")
                if not name.endswith(".rs") or name.endswith("tests.rs") or relative.startswith(CONTENT_ONLY):
                    continue
                with open(os.path.join(path, name), encoding="utf-8") as source:
                    lines = uses_in(source.read())
                if lines:
                    found[relative] = lines
    return found


def self_test() -> None:
    planted = """
    // channel().unwrap();
    let text = "channel().unwrap()";
    let a = generic_channel::channel().unwrap();
    let b = ipc::channel::<Vec<u8>>()
        .map_err(|error| error.to_string())
        .expect("a channel");
    let c = generic_channel::oneshot().expect("a channel");
    let d = GenericCallback::new(move |message| { message.unwrap(); }).expect("a callback");
    let e = GenericCallback::<u32>::new_blocking().unwrap();
    let Some(f) = generic_channel::channel() else { panic!("no channel") };
    let g = webgl_channel().unwrap_or_else(|| unreachable!());
    let h = admit_paint_relay(record, sender, waker).expect("a channel");
    let Some(i) = channel() else { return };
    let j = channel().ok_or(Error)?;
    let k = GenericCallback::new(move |message| { message.unwrap(); })?;
    let (l, m) = mpsc::channel();
    fn channel() -> Option<u32> { None.unwrap() }
    #[cfg(test)]
    mod tests {
        fn n() { channel().unwrap(); }
    }
    #[test]
    fn o() -> [u8; 2] { channel().unwrap(); }
    let p = channel().unwrap();
    let q = GenericReceiverSet::<u32>::new().unwrap();
    """
    found = uses_in(planted)
    assert found == [4, 5, 8, 9, 10, 11, 12, 13, 25, 26], found
    assert problems_of({"a.rs": [4]}, {}), "a place that no line covers is reported"
    assert problems_of({"a.rs": [4, 9]}, {"a.rs": 1}), "one more than the line says is reported"
    assert problems_of({}, {"a.rs": 1}), "a line that covers nothing is reported"
    assert not problems_of({"a.rs": [4]}, {"a.rs": 1})


def main(arguments: list[str]) -> int:
    if "--self-test" in arguments:
        self_test()
        print("check_channel_unwraps: self-test passed")
        return 0
    rest = [argument for argument in arguments if not argument.startswith("--")]
    root = rest[0] if rest else DEFAULT_ROOT
    found = scan(root)
    if "--list" in arguments:
        for file, lines in sorted(found.items()):
            print(f"{file} | {len(lines)} | lines {lines}")
        return 0
    with open(os.path.join(root, ALLOWED), encoding="utf-8") as allowed:
        problems = problems_of(found, read_allowed(allowed.read()))
    for problem in problems:
        print(problem)
    if problems:
        return 1
    print(f"check_channel_unwraps: {len(found)} files with places, all accounted for")
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
