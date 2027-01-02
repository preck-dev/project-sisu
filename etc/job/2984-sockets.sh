#!/usr/bin/env bash
# Copyright (c) Preck.Dev
#
# This Source Code Form is subject to the terms of the Mozilla Public
# License, v. 2.0. If a copy of the MPL was not distributed with this
# file, You can obtain one at https://mozilla.org/MPL/2.0/.

# Issue #2984: check_76_a_process_has_so_many_sockets.
set -euo pipefail
file=preck/broker/tests/datagrams.rs
name=check_76_a_process_has_so_many_sockets
bin="$PWD/target/2984"
mkdir -p "$bin"
cp "$file" "$bin/mended.rs"
summary="$JOB_RESULTS/summary.md"

# edit <variant>: write the test file as this variant has it.
edit() {
    python3 - "$bin/mended.rs" "$file" "$1" <<'PY'
import re, sys
source, target, variant = sys.argv[1:]
text = open(source).read()
drop = "    drop(held.pop());\n"
assert text.count(drop) == 1
if variant.startswith("old"):
    # The test as it was before the mend: it asks once.
    start = text.index(drop) + len(drop)
    end = text.index("\n}\n", start)
    text = (text[:start]
            + "    process.gate.send(open(TEST_PIPELINE_ID).0).unwrap();\n"
            + "    assert!(process.network.try_recv_timeout(WAIT).is_ok());"
            + text[end:])
    text = text.replace("use std::time::{Duration, Instant};", "use std::time::Duration;")
if variant.endswith("late"):
    # The socket is let go half a second later: the test asks before its place is back.
    text = text.replace(drop,
        "    let socket = held.pop();\n"
        "    std::thread::spawn(move || {\n"
        "        std::thread::sleep(Duration::from_millis(500));\n"
        "        drop(socket)\n"
        "    });\n")
if variant == "never":
    text = text.replace(drop, "")
open(target, "w").write(text)
PY
}

# build <variant>: keep the test program of this variant as $bin/<variant>.
build() {
    edit "$1"
    cargo test --locked -p preck-broker --test datagrams --no-run --message-format=json > "$bin/build.json"
    cp "$(python3 -c 'import json, sys
for line in open(sys.argv[1]):
    m = json.loads(line)
    if m.get("executable") and m["target"]["name"] == "datagrams":
        print(m["executable"])' "$bin/build.json")" "$bin/$1"
}

for variant in mended old old-late mended-late never; do build "$variant"; done
cp "$bin/mended.rs" "$file"

echo "| run | result |" >> "$summary"
echo "| --- | --- |" >> "$summary"

# The cause and the mend, without load.
for variant in old-late mended-late never; do
    if "$bin/$variant" "$name" --exact > "$JOB_RESULTS/$variant.log" 2>&1; then result=passed; else result=failed; fi
    echo "| $variant | $result |" >> "$summary"
done

# 200 runs of the whole test program with two busy loops for each processor.
loops=()
for _ in $(seq $((2 * $(nproc)))); do
    sh -c 'while :; do :; done' &
    loops+=($!)
done
trap 'kill "${loops[@]}" 2>/dev/null || true' EXIT
for variant in mended old; do
    failures=0
    for run in $(seq 200); do
        if ! timeout 120 "$bin/$variant" > "$bin/run.log" 2>&1; then
            failures=$((failures + 1))
            cp "$bin/run.log" "$JOB_RESULTS/$variant-failed-$run.log"
        fi
    done
    echo "| 200 runs under load, $variant | $failures failed |" >> "$summary"
done
cat "$summary"
