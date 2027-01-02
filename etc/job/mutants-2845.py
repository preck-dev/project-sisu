#!/usr/bin/env python3
# Mutants for the pieces of a streamed request body: each one takes a rule out, and a test must
# Copyright (c) Preck.Dev
#
# This Source Code Form is subject to the terms of the Mozilla Public
# License, v. 2.0. If a copy of the MPL was not distributed with this
# file, You can obtain one at https://mozilla.org/MPL/2.0/.
#
# fail. Part 1: the unit tests of the network. Part 2: the tests from a page.
import os
import pathlib
import subprocess

NET = "components/net/http_loader.rs"
UNIT = ["cargo", "test", "-p", "servo-net", "--lib", "--", "http_loader::tests"]
NAME = "test_a_streamed_body_waits_for_a_slow_server_over_http1"
PAGE = ["cargo", "test", "-p", "servo", "--test", "engine", "--", "--exact", "engine::large_uploads::" + NAME]
SEVERAL = ["cargo", "test", "-p", "servo", "--test", "multiprocess", "--", NAME]

PARTS = {
    1: [
        ("baseline", None, None, None, UNIT),
        ("asks-without-waiting-for-the-piece-to-go", NET,
         "if goes.await.is_ok() {", "let _goes = goes;\n                    if false {", UNIT),
        ("no-room-of-a-process", NET,
         "let permit = match &room {", "let permit = match &None::<StdArc<Semaphore>> {", UNIT),
        ("unasked-piece-taken", NET,
         """let Some(Asked { room, gone }) = asked.lock().take() else {
                refuse("A piece of a request body came that nobody asked for.");
                return;
            };""",
         """let (room, gone) = match asked.lock().take() {
                Some(Asked { room, gone }) => (room, gone),
                None => (None, oneshot::channel().0),
            };""", UNIT),
        ("no-size-limit", NET, "if streamed && bytes.len() > BODY_PIECE_LIMIT {", "if false {", UNIT),
        ("not-counted", NET, "unreadable_report.tell(why);", "", UNIT),
        ("room-kept-when-writer-goes", NET,
         "() = over.cancelled() => {},", "() = std::future::pending() => { over.cancel() },", UNIT),
    ],
    2: [
        ("baseline-one-process", None, None, None, PAGE),
        ("baseline-several", None, None, None, SEVERAL),
        ("chunk-converted-one-by-one", "components/script/dom/stream/readablestream.rs",
         "if array.is_shared() {", "if true {", PAGE),
        ("stall-time-not-stopped", NET,
         "let _ = watch.send(false);", "", PAGE),
        ("page-does-not-cut", "components/shared/net/request.rs",
         "*sent = data.len().min(start + limit);", "let _ = limit;\n    *sent = data.len();", SEVERAL),
        ("asks-without-waiting-page", NET,
         "if goes.await.is_ok() {", "let _goes = goes;\n                    if false {", PAGE),
    ],
}

results = pathlib.Path(os.environ["JOB_RESULTS"])
results.mkdir(parents=True, exist_ok=True)
summary = results / "summary.md"
for name, path, old, new, command in PARTS[int(os.environ["JOB_PART"])]:
    original = None
    if path:
        original = pathlib.Path(path).read_text()
        assert original.count(old) >= 1, name
        pathlib.Path(path).write_text(original.replace(old, new, 1))
    log = results / f"{name}.log"
    with log.open("w") as out:
        try:
            code = subprocess.run(command, stdout=out, stderr=subprocess.STDOUT, timeout=2400).returncode
        except subprocess.TimeoutExpired:
            code = "timeout"
    if path:
        pathlib.Path(path).write_text(original)
    lines = log.read_text(errors="replace").splitlines()
    told = [line for line in lines
            if line.startswith(("test result", "error", "warning: unused")) or "FAILED" in line or "panicked" in line]
    with summary.open("a") as out:
        out.write(f"## {name}: exit {code}\n```\n" + "\n".join(told[:30]) + "\n```\n")
    print(name, code, *told[:30], sep="\n", flush=True)
